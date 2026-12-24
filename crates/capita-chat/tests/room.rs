// SPDX-License-Identifier: AGPL-3.0-only
//! Rooms (ADR 0110): who gets in, who changes them, who is read – and what
//! a changed app of a member or of the opener can do. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::{MemoryChain, Trusted};
use capita_chat::check::Identity;
use capita_chat::group::{chat_of, Change, ChatDevice, ChatGroup};
use capita_chat::message::ChatMessage;
use capita_chat::name::{clean, MAX_CHOSEN};
use capita_chat::rights::{may_chat, may_meet, may_post, Denied, Writer};
use capita_chat::room::{Room, RoomKind};
use capita_chat::{ChatError, Context};
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};

const TODAY: u32 = 20_500;
const DAYS: u32 = 30;
const MAX: usize = 4;
const AUDIENCE: Audience = Audience([7; 32]);

#[derive(Default)]
struct World {
    chain: MemoryChain,
    trusted: Trusted,
}

struct Member {
    seed: u8,
    account: AccountBytes,
    device: ChatDevice,
}

impl World {
    fn ctx(&self) -> Context<'_, MemoryChain> {
        self.on(TODAY)
    }

    fn on(&self, today: u32) -> Context<'_, MemoryChain> {
        Context {
            chain: &self.chain,
            audience: AUDIENCE,
            trusted: &self.trusted,
            today,
            cert_days: DAYS,
        }
    }

    fn member(&mut self, seed: u8, verified: bool) -> Member {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let signer = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        let account = account_of(&signer);
        self.chain.open(account, signer);
        if verified {
            self.chain.verify(&account, [seed; 32]);
        }
        let mut device = ChatDevice::from_seed(&[seed + 100; 32]).unwrap();
        device.set_identity(identity(seed, account, &device));
        Member {
            seed,
            account,
            device,
        }
    }
}

fn identity(seed: u8, account: AccountBytes, device: &ChatDevice) -> Identity {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let cert = ChatCert {
        account,
        signer: DeviceKey::Ed25519(key.verifying_key().to_bytes()),
        chat_key: device.chat_key().unwrap(),
        kind: Kind::Person,
        from_day: TODAY,
        until_day: TODAY + DAYS - 1,
    };
    let proof = Proof::Ed25519(key.sign(&cert.challenge(&AUDIENCE)).to_bytes());
    Identity {
        cert: SignedCert { cert, proof },
        name: None,
        chosen: Some(device.sign_name(&account, &format!("M {seed}")).unwrap()),
    }
}

fn key(m: &Member) -> [u8; 32] {
    m.device.chat_key().unwrap()
}

fn room(kind: RoomKind, opener: &Member) -> Room {
    Room {
        kind,
        opener: key(opener),
        account: opener.account,
        salt: [1; 16],
        title: "Garden".into(),
    }
}

/// The opener lets `guest` in, `others` hear of it.
fn let_in(
    w: &World,
    r: &Room,
    opener: (&Member, &mut ChatGroup),
    guest: &Member,
    others: &mut [(&Member, &mut ChatGroup)],
) -> ChatGroup {
    let c = w.ctx();
    let kp = guest.device.key_package().unwrap();
    let added = opener.1.admit(&opener.0.device, &c, r, &kp, MAX).unwrap();
    for (m, g) in others {
        let change = g.take_change(&m.device, r, &added.commit, MAX).unwrap();
        let Change::Members(came) = change else {
            panic!("somebody came")
        };
        assert_eq!(came[0].cert.cert.account, guest.account);
    }
    guest.device.join_room(&c, &added.welcome, r, MAX).unwrap()
}

fn say(w: &World, from: &Member, g: &mut ChatGroup) -> Vec<u8> {
    let sent = g.send(&from.device, &w.ctx(), &ChatMessage::new("hi"));
    sent.unwrap().wire
}

fn hears(w: &World, to: &Member, g: &mut ChatGroup, wire: &[u8]) -> Result<[u8; 32], ChatError> {
    g.take(&to.device, &w.ctx(), wire, |_| None)
        .map(|m| m.chat_key)
}

#[test]
fn a_room_for_everybody_people_come_talk_and_go() {
    let mut w = World::default();
    let (a, b, c) = (w.member(1, true), w.member(2, false), w.member(3, true));
    let r = room(RoomKind::All, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let mut gb = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
    // Written before Carol came, read after: still readable.
    let early = say(&w, &b, &mut gb);
    let mut gc = let_in(&w, &r, (&a, &mut ga), &c, &mut [(&b, &mut gb)]);
    assert_eq!(hears(&w, &a, &mut ga, &early), Ok(key(&b)));
    assert_eq!(chat_of(&early).unwrap(), r.id().unwrap());
    // … but not by her: what was said before she came is not hers.
    assert!(hears(&w, &c, &mut gc, &early).is_err());
    let wire = say(&w, &b, &mut gb);
    assert_eq!(hears(&w, &a, &mut ga, &wire), Ok(key(&b)));
    assert_eq!(hears(&w, &c, &mut gc, &wire), Ok(key(&b)));

    // Bob goes: nobody reads him any more, he reads nobody.
    let late = say(&w, &b, &mut gb);
    let commit = ga.remove(&a.device, &[key(&b)]).unwrap().unwrap();
    assert_eq!(
        gc.take_change(&c.device, &r, &commit, MAX),
        Ok(Change::Members(vec![]))
    );
    assert_eq!(gb.take_change(&b.device, &r, &commit, MAX), Ok(Change::Out));
    assert!(hears(&w, &a, &mut ga, &late).is_err());
    let wire = say(&w, &c, &mut gc);
    assert_eq!(hears(&w, &a, &mut ga, &wire), Ok(key(&c)));
    assert!(hears(&w, &b, &mut gb, &wire).is_err());
    assert_eq!(ga.remove(&a.device, &[key(&b)]), Ok(None));
}

#[test]
fn a_message_that_overtakes_the_change_before_it_waits() {
    let mut w = World::default();
    let (a, b, c) = (w.member(1, true), w.member(2, false), w.member(3, true));
    let r = room(RoomKind::All, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let mut gb = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
    let kp = c.device.key_package().unwrap();
    let added = ga.admit(&a.device, &w.ctx(), &r, &kp, MAX).unwrap();
    let wire = say(&w, &a, &mut ga);
    assert_eq!(hears(&w, &b, &mut gb, &wire), Err(ChatError::Early));
    gb.take_change(&b.device, &r, &added.commit, MAX).unwrap();
    assert_eq!(hears(&w, &b, &mut gb, &wire), Ok(key(&a)));
}

#[test]
fn only_those_a_room_is_for_get_in() {
    let mut w = World::default();
    let (v, u) = (w.member(1, true), w.member(2, false));
    let (v2, u2) = (w.member(3, true), w.member(4, false));
    let young = w.member(5, true);
    w.chain.update(&young.account, |i| i.minor = true);
    let lapsed = w.member(6, true);
    w.chain.update(&lapsed.account, |i| {
        i.verified = false;
        i.minor = true;
    });
    let denied = |d| Err(ChatError::Denied(d));
    let open = |m: &Member, kind| {
        let made = m.device.create_room(&w.ctx(), &room(kind, m));
        made.map(|_| ())
    };
    assert_eq!(open(&u, RoomKind::Verified), denied(Denied::NotVerified));
    assert_eq!(open(&v, RoomKind::Unverified), denied(Denied::Verified));
    assert_eq!(open(&young, RoomKind::All), denied(Denied::Minor));
    assert_eq!(open(&lapsed, RoomKind::Unverified), denied(Denied::Minor));

    let enter = |opener: &Member, kind, guest: &Member| {
        let r = room(kind, opener);
        let c = w.ctx();
        let mut g = opener.device.create_room(&c, &r).unwrap();
        let kp = guest.device.key_package().unwrap();
        let added = g.admit(&opener.device, &c, &r, &kp, MAX);
        g.forget(&opener.device).unwrap();
        added.map(|_| ())
    };
    use RoomKind::{All, Unverified, Verified};
    assert_eq!(enter(&v, All, &u), Ok(()));
    assert_eq!(enter(&u, All, &v), Ok(()));
    assert_eq!(enter(&v, All, &young), denied(Denied::Minor));
    assert_eq!(enter(&v, Verified, &v2), Ok(()));
    assert_eq!(enter(&v, Verified, &young), Ok(()));
    assert_eq!(enter(&v, Verified, &u), denied(Denied::NotVerified));
    assert_eq!(enter(&v, Verified, &lapsed), denied(Denied::NotVerified));
    assert_eq!(enter(&u, Unverified, &u2), Ok(()));
    assert_eq!(enter(&u, Unverified, &v), denied(Denied::Verified));
    assert_eq!(enter(&u, Unverified, &lapsed), denied(Denied::Minor));
}

#[test]
fn a_changed_opener_lets_somebody_in_who_does_not_belong() {
    let mut w = World::default();
    let (a, b, u) = (w.member(1, true), w.member(2, true), w.member(3, false));
    let r = room(RoomKind::Verified, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let mut gb = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
    // Her app does not ask whether the guest may be here.
    let kp = u.device.key_package().unwrap();
    let added = ga.add(&a.device, &w.ctx(), &kp).unwrap();
    // The guest's own app stays out.
    assert_eq!(
        u.device.join_room(&w.ctx(), &added.welcome, &r, MAX).err(),
        Some(ChatError::Denied(Denied::NotVerified))
    );
    // Bob's takes the change, and says who does not belong: he writes
    // nothing for them.
    gb.take_change(&b.device, &r, &added.commit, MAX).unwrap();
    assert_eq!(gb.misfits(&w.ctx(), &r, |_| None), vec![key(&u)]);
    // A guest shown under a verified account they have no key of.
    let mut forged = w.member(4, false);
    let mut shown = forged.device.identity().unwrap().clone();
    shown.cert.cert.account = b.account;
    shown.chosen = None;
    forged.device.set_identity(shown);
    let kp = forged.device.key_package().unwrap();
    assert!(ga.add(&a.device, &w.ctx(), &kp).is_err());
    // A phone that was off for long is no stranger.
    assert_eq!(ga.misfits(&w.on(TODAY + 400), &r, |_| None), vec![key(&u)]);
    // One who loses the verification is one, from that day.
    w.chain.update(&b.account, |i| i.verified = false);
    assert_eq!(ga.misfits(&w.ctx(), &r, |_| None).len(), 2);
}

#[test]
fn nobody_but_the_opener_changes_a_room() {
    // Bob's changed app lets Dora in, or throws Carol out.
    for lets_in in [true, false] {
        let mut w = World::default();
        let (a, b, c) = (w.member(1, true), w.member(2, false), w.member(3, false));
        let d = w.member(4, false);
        let r = room(RoomKind::All, &a);
        let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
        let mut gb = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
        let mut gc = let_in(&w, &r, (&a, &mut ga), &c, &mut [(&b, &mut gb)]);
        let commit = if lets_in {
            let kp = d.device.key_package().unwrap();
            let added = gb.add(&b.device, &w.ctx(), &kp).unwrap();
            // Nor does Dora take his welcome for the room's.
            let joined = d.device.join_room(&w.ctx(), &added.welcome, &r, MAX);
            assert_eq!(
                joined.err(),
                Some(ChatError::Malformed("not the room asked for"))
            );
            added.commit
        } else {
            gb.remove(&b.device, &[key(&c)]).unwrap().unwrap()
        };
        for (m, g) in [(&a, &mut ga), (&c, &mut gc)] {
            assert_eq!(
                g.take_change(&m.device, &r, &commit, MAX),
                Err(ChatError::Malformed("a change by somebody else"))
            );
            assert_eq!(g.members().len(), 3);
        }
        // The room goes on.
        let wire = say(&w, &c, &mut gc);
        assert_eq!(hears(&w, &a, &mut ga, &wire), Ok(key(&c)));
    }
}

#[test]
fn a_welcome_is_only_for_the_room_asked_for_and_a_room_has_an_end() {
    let mut w = World::default();
    let (a, b) = (w.member(1, true), w.member(2, false));
    let r = room(RoomKind::All, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let kp = b.device.key_package().unwrap();
    let added = ga.admit(&a.device, &w.ctx(), &r, &kp, MAX).unwrap();
    // Reading a welcome uses up the key it was made for.
    let before = b.device.kept();
    // The code said another title, or that it is for others.
    for other in [
        Room {
            title: "Party".into(),
            ..r.clone()
        },
        Room {
            salt: [2; 16],
            ..r.clone()
        },
        Room {
            opener: key(&b),
            ..r.clone()
        },
    ] {
        assert!(b
            .device
            .join_room(&w.ctx(), &added.welcome, &other, MAX)
            .is_err());
        b.device.put_back(before.clone());
    }
    // A chat of two never takes the place of a room.
    let pair = b.device.join_pair(&w.ctx(), &added.welcome, |_, _| true);
    assert_eq!(pair.err(), Some(ChatError::Malformed("not a chat of two")));
    b.device.put_back(before);
    assert!(b
        .device
        .join_room(&w.ctx(), &added.welcome, &r, MAX)
        .is_ok());

    for seed in 3..5 {
        let m = w.member(seed, false);
        let kp = m.device.key_package().unwrap();
        ga.admit(&a.device, &w.ctx(), &r, &kp, MAX).unwrap();
    }
    let m = w.member(9, false);
    let kp = m.device.key_package().unwrap();
    let full = ga.admit(&a.device, &w.ctx(), &r, &kp, MAX);
    assert_eq!(full.err(), Some(ChatError::Full));
}

#[test]
fn a_banned_or_second_account_does_not_write_in_a_room() {
    let mut w = World::default();
    let (a, b) = (w.member(1, true), w.member(2, false));
    let r = room(RoomKind::All, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let mut gb = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
    let wire = say(&w, &b, &mut gb);
    w.chain.update(&b.account, |i| i.active = false);
    assert_eq!(
        hears(&w, &a, &mut ga, &wire),
        Err(ChatError::Denied(Denied::Inactive))
    );
    // Who the chain knows by another, older account is no newcomer, also
    // once this account's verification ran out.
    let double = w.member(3, false);
    w.chain.verify(&double.account, [1; 32]);
    w.chain.update(&double.account, |i| i.verified = false);
    assert_eq!(
        may_chat(&w.chain, &double.account, TODAY),
        Err(Denied::SecondAccount)
    );
}

#[test]
fn unverified_people_and_minors_do_not_meet_and_forums_stay_for_verified() {
    let who = |verified, minor| Writer {
        counted: [0; 32],
        verified,
        minor,
    };
    let (adult, young, new) = (who(true, false), who(true, true), who(false, false));
    let lapsed = who(false, true);
    let no = Err(Denied::Minor);
    for (a, b, may) in [
        (adult, young, Ok(())),
        (young, young, Ok(())),
        (adult, new, Ok(())),
        (new, new, Ok(())),
        (young, new, no),
        (lapsed, new, no),
        (lapsed, young, no),
        (lapsed, adult, Ok(())),
    ] {
        assert_eq!(may_meet(&a, &b), may);
        assert_eq!(may_meet(&b, &a), may);
    }
    let mut w = World::default();
    let u = w.member(1, false);
    assert!(may_chat(&w.chain, &u.account, TODAY).is_ok());
    assert_eq!(
        may_post(&w.chain, &u.account, TODAY),
        Err(Denied::NotVerified)
    );
    assert_eq!(u.seed, 1);
}

#[test]
fn a_name_never_looks_like_a_tick() {
    let c = |t: &str| clean(t, MAX_CHOSEN);
    for good in [
        "Jörg-Peter O’Neil",
        "محمد",
        "नमस्ते",
        "山田 太郎",
        "می‌خواهم",
        "R2 (Köln)",
    ] {
        assert_eq!(c(good).as_deref(), Some(good));
    }
    for (bad, left) in [
        ("Eva ✓", "Eva"),
        ("Eva ✔️", "Eva"),
        ("Eva ☑✅", "Eva"),
        ("Eva 🗸", "Eva"),
        ("Eva √", "Eva"),
        ("Eva \u{E0001}\u{FE0F}", "Eva"),
        ("\u{202E}avE\u{2066}", "avE"),
        ("a\u{200B}\u{AD}b", "ab"),
        ("Eva\n\n  verified", "Eva verified"),
        ("https://x.example/a@b", "httpsx.exampleab"),
    ] {
        assert_eq!(c(bad).as_deref(), Some(left), "{bad:?}");
    }
    assert_eq!(c(" ✓ .. "), None);
    assert_eq!(c(&"ä".repeat(99)).unwrap().chars().count(), MAX_CHOSEN);
}

/// Review of task 2.72: a key package that ends soon would leave behind
/// everybody who hears of its owner later.
#[test]
fn how_long_a_guest_holds_can_be_asked() {
    let mut w = World::default();
    let a = w.member(1, false);
    let kp = a.device.key_package().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(a.device.lasts(&kp, now + 30 * 86_400), Ok(true));
    assert_eq!(a.device.lasts(&kp, now + 100 * 86_400), Ok(false));
    assert!(a.device.lasts(&kp[1..], now).is_err());
}

/// Review of task 2.72: who changes the key of their account stays in, once
/// they show their phone signed with the new one.
#[test]
fn a_new_account_key_is_no_reason_to_leave() {
    let mut w = World::default();
    let (a, b) = (w.member(1, true), w.member(2, true));
    let r = room(RoomKind::All, &a);
    let mut ga = a.device.create_room(&w.ctx(), &r).unwrap();
    let _ = let_in(&w, &r, (&a, &mut ga), &b, &mut []);
    let new = SigningKey::from_bytes(&[77; 32]);
    let signer = DeviceKey::Ed25519(new.verifying_key().to_bytes());
    w.chain
        .update(&b.account, |i| i.keys = vec![signer.clone()]);
    assert_eq!(ga.misfits(&w.ctx(), &r, |_| None), vec![key(&b)]);

    let mut shown = identity(2, b.account, &b.device);
    shown.cert.cert.signer = signer;
    let challenge = shown.cert.cert.challenge(&AUDIENCE);
    let mut forged = shown.clone();
    shown.cert.proof = Proof::Ed25519(new.sign(&challenge).to_bytes());
    assert!(ga.misfits(&w.ctx(), &r, |_| Some(shown.clone())).is_empty());
    // Not with a signature that is none, nor as somebody else.
    forged.cert.proof = Proof::Ed25519([1; 64]);
    assert_eq!(
        ga.misfits(&w.ctx(), &r, |_| Some(forged.clone())),
        vec![key(&b)]
    );
    let other = identity(1, a.account, &b.device);
    assert_eq!(
        ga.misfits(&w.ctx(), &r, |_| Some(other.clone())),
        vec![key(&b)]
    );
}

/// Review of task 2.72: the market passes over a ban of the chat, so the ban
/// must not stand before the missing check.
#[test]
fn a_ban_does_not_hide_that_somebody_is_not_verified() {
    let mut w = World::default();
    let a = w.member(1, false);
    let until = TODAY + 3;
    w.chain
        .update(&a.account, |i| i.posting_ban_until = Some(until));
    assert_eq!(
        may_post(&w.chain, &a.account, TODAY),
        Err(Denied::NotVerified)
    );
    assert_eq!(
        may_chat(&w.chain, &a.account, TODAY),
        Err(Denied::PostingBan { until })
    );
}
