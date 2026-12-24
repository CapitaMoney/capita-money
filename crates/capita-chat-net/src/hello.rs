// SPDX-License-Identifier: AGPL-3.0-only
//! The first words on every connection: both sides show who they are.
//!
//! The dialing side opens the first stream and shows itself; the other side
//! checks, then shows itself (or says why not). A **member** shows its
//! identity (chat certificate + name card) and its reach card; the reach
//! card must name the network key the handshake of the transport proved.
//! So every connection belongs to a Capita account on the chain – checked
//! by the app itself, no server says so.
//!
//! A **host** (a mailbox or forum keeper, alpha: the owner's mini server)
//! shows no identity: a device trusts a host because its own reach card, or
//! its settings, name that host's network key. A host meets members only.

use capita_chat::chain::ChainView;
use capita_chat::check::Identity;
use capita_chat::codec::{put_long, Reader};
use capita_chat::reach::SignedReach;

use crate::check::{Checker, Member};
use crate::error::Refusal;
use crate::transport::{finish, read_frame, write_frame, Connection, NetKey};
use crate::wire::MAX_SMALL;
use crate::NetError;

const HELLO: u8 = b'H';
const REFUSED: u8 = b'R';
const VERSION: u8 = 1;

/// How this side shows itself.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // made once per connection or message and moved on; a box gains nothing
pub enum Role {
    /// A member's device.
    Member {
        /// Its identity.
        identity: Identity,
        /// Its reach card.
        reach: SignedReach,
    },
    /// A host of mailboxes and forums.
    Host,
}

/// Who the other side turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // made once per connection or message and moved on; a box gains nothing
pub enum Peer {
    /// A member whose identity and reach card hold.
    Member(Member),
    /// A host this side trusts, by its network key.
    Host(NetKey),
}

impl Peer {
    /// The member, if it is one.
    #[must_use]
    pub fn member(&self) -> Option<&Member> {
        match self {
            Self::Member(m) => Some(m),
            Self::Host(_) => None,
        }
    }
}

fn hello_bytes(me: &Role) -> Result<Vec<u8>, NetError> {
    let mut out = vec![HELLO, VERSION];
    match me {
        Role::Member { identity, reach } => {
            out.push(1);
            // Without the name: the dialing side shows itself before it
            // knows who answers, and a mailbox needs no names. Who chats
            // gets the name in the request, the welcome and the card.
            let nameless = Identity {
                cert: identity.cert.clone(),
                name: None,
                chosen: None,
            };
            put_long(&mut out, &nameless.to_bytes()?, "identity")?;
            put_long(&mut out, &reach.to_bytes()?, "reach")?;
        }
        Role::Host => out.push(2),
    }
    Ok(out)
}

#[allow(clippy::large_enum_variant)] // made once per connection or message and moved on; a box gains nothing
enum Shown {
    Member(Identity, SignedReach),
    Host,
}

fn parse(bytes: &[u8]) -> Result<Shown, Refusal> {
    let mut r = Reader::new(bytes);
    let bad = |_| Refusal::Malformed;
    if r.u8("hello").map_err(bad)? != HELLO || r.u8("version").map_err(bad)? != VERSION {
        return Err(Refusal::Malformed);
    }
    let shown = match r.u8("role").map_err(bad)? {
        1 => {
            let identity = Identity::from_bytes(r.long("identity").map_err(bad)?)
                .map_err(|_| Refusal::Identity)?;
            let reach = SignedReach::from_bytes(r.long("reach").map_err(bad)?)
                .map_err(|_| Refusal::Reach)?;
            Shown::Member(identity, reach)
        }
        2 => Shown::Host,
        _ => return Err(Refusal::Malformed),
    };
    r.end("hello").map_err(bad)?;
    Ok(shown)
}

/// Before [`check`]: what the chain says about the account shown.
async fn look_up<C: ChainView>(shown: &Shown, checker: &Checker<C>) -> Result<(), Refusal> {
    match shown {
        Shown::Member(identity, _) => checker.refresh(&identity.cert.cert.account).await,
        Shown::Host => Ok(()),
    }
}

fn check<C: ChainView>(
    shown: Shown,
    remote: &NetKey,
    checker: &Checker<C>,
    trusted_host: &(dyn Fn(&NetKey) -> bool + Send + Sync),
    i_am_host: bool,
) -> Result<Peer, Refusal> {
    match shown {
        Shown::Member(identity, reach) => {
            let chat_key = identity.cert.cert.chat_key;
            let checked = checker
                .with(|ctx| ctx.identity(&identity, &chat_key))
                .map_err(|e| Refusal::of(&e))?;
            checker
                .reach(&chat_key, &reach)
                .map_err(|_| Refusal::Reach)?;
            if &reach.reach.device.key != remote {
                return Err(Refusal::Reach);
            }
            Ok(Peer::Member(Member {
                checked,
                identity,
                reach,
            }))
        }
        Shown::Host if !i_am_host && trusted_host(remote) => Ok(Peer::Host(*remote)),
        Shown::Host => Err(Refusal::Role),
    }
}

fn answer_of(bytes: &[u8]) -> Result<Shown, NetError> {
    if bytes.first() == Some(&REFUSED) {
        let why = bytes.get(1).copied().unwrap_or(0);
        return Err(NetError::Refused(Refusal::from_byte(why)));
    }
    parse(bytes).map_err(NetError::Refused)
}

/// The dialing side: shows `me`, then checks the other side.
///
/// # Errors
/// The other side refused (why), or did not hold up here.
pub async fn dial<T: Connection, C: ChainView>(
    conn: &T,
    me: &Role,
    checker: &Checker<C>,
    trusted_host: &(dyn Fn(&NetKey) -> bool + Send + Sync),
) -> Result<Peer, NetError> {
    let (mut w, mut r) = conn.open().await?;
    write_frame(&mut w, &hello_bytes(me)?).await?;
    let answer = read_frame(&mut r, MAX_SMALL).await?;
    finish(&mut w).await;
    let shown = answer_of(&answer)?;
    look_up(&shown, checker).await.map_err(NetError::Refused)?;
    check(
        shown,
        &conn.remote(),
        checker,
        trusted_host,
        matches!(me, Role::Host),
    )
    .map_err(NetError::Refused)
}

/// The answering side: checks what the other side shows, then shows `me`
/// or says why not.
///
/// # Errors
/// What did not hold, after telling the other side.
pub async fn answer<T: Connection, C: ChainView>(
    conn: &T,
    me: &Role,
    checker: &Checker<C>,
    trusted_host: &(dyn Fn(&NetKey) -> bool + Send + Sync),
) -> Result<Peer, NetError> {
    let (mut w, mut r) = conn.accept().await?;
    let bytes = read_frame(&mut r, MAX_SMALL).await?;
    let mut shown = parse(&bytes);
    if let Ok(s) = &shown {
        if let Err(why) = look_up(s, checker).await {
            shown = Err(why);
        }
    }
    let result = shown.and_then(|shown| {
        check(
            shown,
            &conn.remote(),
            checker,
            trusted_host,
            matches!(me, Role::Host),
        )
    });
    match result {
        Ok(peer) => {
            write_frame(&mut w, &hello_bytes(me)?).await?;
            finish(&mut w).await;
            Ok(peer)
        }
        Err(why) => {
            let _ = write_frame(&mut w, &[REFUSED, why.byte()]).await;
            finish(&mut w).await;
            Err(NetError::Refused(why))
        }
    }
}
