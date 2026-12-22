// SPDX-License-Identifier: AGPL-3.0-only
//! Requests and answers as bytes. One request per stream: the asking side
//! opens a stream and writes the request as one frame; the other side
//! answers with one or more frames. Integers little-endian, as in
//! `capita-chat`.

use capita_chat::codec::{put_long, Reader};
use capita_chat::ChatError;

use crate::error::Refusal;
use crate::NetError;

/// Most letters in one deposit; a sender with more receivers at one
/// mailbox sends several deposits with the same id (counted once).
pub const MAX_DEPOSIT_ITEMS: usize = 256;
/// Largest deposit frame, in bytes.
pub const MAX_DEPOSIT_BYTES: usize = 8 * 1024 * 1024;
/// Largest small frame (hello, short requests, answers without letters).
pub const MAX_SMALL: usize = 16 * 1024;

fn malformed(_: ChatError) -> NetError {
    NetError::Malformed("frame")
}

/// What one side asks of the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Here is a sealed letter for you (device to device).
    Letter(Vec<u8>),
    /// Keep a box for me; my reach card names you as my mailbox (device to
    /// host).
    Register(Vec<u8>),
    /// Keep these sealed letters for these boxes (device to host). `id`:
    /// the letter's id, the same for every box – the quota counts it once.
    Deposit {
        /// The letter's id ([`capita_chat::seal::Letter::id`]).
        id: [u8; 32],
        /// Box (the receiving device's chat key) and the letter sealed to it.
        items: Vec<([u8; 32], Vec<u8>)>,
    },
    /// Give me what my box holds, at most `max` letters (device to host).
    Fetch {
        /// The oldest letters to pass over: they came before and stay.
        skip: u32,
        /// Most letters in this answer.
        max: u32,
    },
    /// Keep the posts of this forum for those who were offline (device to
    /// host).
    Keep {
        /// The forum.
        forum: [u8; 32],
    },
    /// Give me the posts of a forum from this day on (device to host).
    Sync {
        /// The forum.
        forum: [u8; 32],
        /// First day wanted.
        since_day: u32,
    },
    /// Give me the reach card registered for this box (device to host).
    Lookup {
        /// The device's chat key.
        chat_key: [u8; 32],
    },
}

impl Request {
    /// The request as one frame.
    ///
    /// # Errors
    /// More than [`MAX_DEPOSIT_ITEMS`] letters; parts too long.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NetError> {
        let mut out = Vec::with_capacity(64);
        match self {
            Self::Letter(sealed) => {
                out.push(1);
                put_long(&mut out, sealed, "letter").map_err(malformed)?;
            }
            Self::Register(reach) => {
                out.push(2);
                put_long(&mut out, reach, "reach").map_err(malformed)?;
            }
            Self::Deposit { id, items } => {
                if items.is_empty() || items.len() > MAX_DEPOSIT_ITEMS {
                    return Err(NetError::Malformed("deposit size"));
                }
                out.push(3);
                out.extend_from_slice(id);
                let n = u16::try_from(items.len()).map_err(|_| NetError::TooLarge)?;
                out.extend_from_slice(&n.to_le_bytes());
                for (b, sealed) in items {
                    out.extend_from_slice(b);
                    put_long(&mut out, sealed, "letter").map_err(malformed)?;
                }
            }
            Self::Fetch { skip, max } => {
                out.push(4);
                out.extend_from_slice(&skip.to_le_bytes());
                out.extend_from_slice(&max.to_le_bytes());
            }
            Self::Keep { forum } => {
                out.push(5);
                out.extend_from_slice(forum);
            }
            Self::Sync { forum, since_day } => {
                out.push(6);
                out.extend_from_slice(forum);
                out.extend_from_slice(&since_day.to_le_bytes());
            }
            Self::Lookup { chat_key } => {
                out.push(7);
                out.extend_from_slice(chat_key);
            }
        }
        Ok(out)
    }

    /// Reads what [`Request::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no request.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        let mut r = Reader::new(bytes);
        let req = match r.u8("request").map_err(malformed)? {
            1 => Self::Letter(r.long("letter").map_err(malformed)?.to_vec()),
            2 => Self::Register(r.long("reach").map_err(malformed)?.to_vec()),
            3 => {
                let id = r.array("id").map_err(malformed)?;
                let n = usize::from(r.u16("items").map_err(malformed)?);
                if n == 0 || n > MAX_DEPOSIT_ITEMS {
                    return Err(NetError::Malformed("deposit size"));
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    let b = r.array("box").map_err(malformed)?;
                    let sealed = r.long("letter").map_err(malformed)?.to_vec();
                    items.push((b, sealed));
                }
                Self::Deposit { id, items }
            }
            4 => Self::Fetch {
                skip: r.u32("skip").map_err(malformed)?,
                max: r.u32("max").map_err(malformed)?,
            },
            5 => Self::Keep {
                forum: r.array("forum").map_err(malformed)?,
            },
            6 => Self::Sync {
                forum: r.array("forum").map_err(malformed)?,
                since_day: r.u32("since").map_err(malformed)?,
            },
            7 => Self::Lookup {
                chat_key: r.array("chat key").map_err(malformed)?,
            },
            _ => return Err(NetError::Refused(Refusal::Unsupported)),
        };
        r.end("request").map_err(malformed)?;
        Ok(req)
    }
}

/// One stored letter as a host hands it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The letter's id, as the sender gave it.
    pub id: [u8; 32],
    /// When it arrived (seconds since 1970-01-01).
    pub at: u64,
    /// The sealed letter.
    pub sealed: Vec<u8>,
}

/// An answer frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Done.
    Ok,
    /// No, and why.
    Refused(Refusal),
    /// For each letter of a deposit, in order: kept (`None`) or why not.
    Deposited(Vec<Option<Refusal>>),
    /// One letter of a fetch.
    Item(Item),
    /// No more items or posts.
    End,
    /// One forum post (its bytes, `capita_chat::post::SignedPost`).
    Post(Vec<u8>),
    /// A reach card (its bytes).
    Reach(Vec<u8>),
    /// The ids of fetched letters the device took (device to host, after
    /// [`Reply::End`] of a fetch): the host deletes them.
    Ack(Vec<[u8; 32]>),
}

impl Reply {
    /// The answer as one frame.
    ///
    /// # Errors
    /// Parts too long.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NetError> {
        let mut out = Vec::with_capacity(64);
        match self {
            Self::Ok => out.push(0),
            Self::Refused(why) => {
                out.push(1);
                out.push(why.byte());
            }
            Self::Deposited(list) => {
                out.push(2);
                let n = u16::try_from(list.len()).map_err(|_| NetError::TooLarge)?;
                out.extend_from_slice(&n.to_le_bytes());
                for s in list {
                    out.push(s.map_or(0, Refusal::byte));
                }
            }
            Self::Item(item) => {
                out.push(3);
                out.extend_from_slice(&item.id);
                out.extend_from_slice(&item.at.to_le_bytes());
                put_long(&mut out, &item.sealed, "letter").map_err(malformed)?;
            }
            Self::End => out.push(4),
            Self::Post(bytes) => {
                out.push(5);
                put_long(&mut out, bytes, "post").map_err(malformed)?;
            }
            Self::Reach(bytes) => {
                out.push(6);
                put_long(&mut out, bytes, "reach").map_err(malformed)?;
            }
            Self::Ack(ids) => {
                out.push(7);
                let n = u16::try_from(ids.len()).map_err(|_| NetError::TooLarge)?;
                out.extend_from_slice(&n.to_le_bytes());
                for id in ids {
                    out.extend_from_slice(id);
                }
            }
        }
        Ok(out)
    }

    /// Reads what [`Reply::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no answer.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        let mut r = Reader::new(bytes);
        let reply = match r.u8("reply").map_err(malformed)? {
            0 => Self::Ok,
            1 => Self::Refused(Refusal::from_byte(r.u8("why").map_err(malformed)?)),
            2 => {
                let n = usize::from(r.u16("n").map_err(malformed)?);
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(match r.u8("status").map_err(malformed)? {
                        0 => None,
                        b => Some(Refusal::from_byte(b)),
                    });
                }
                Self::Deposited(list)
            }
            3 => {
                let id = r.array("id").map_err(malformed)?;
                let at = u64::from_le_bytes(r.array("at").map_err(malformed)?);
                let sealed = r.long("letter").map_err(malformed)?.to_vec();
                Self::Item(Item { id, at, sealed })
            }
            4 => Self::End,
            5 => Self::Post(r.long("post").map_err(malformed)?.to_vec()),
            6 => Self::Reach(r.long("reach").map_err(malformed)?.to_vec()),
            7 => {
                let n = usize::from(r.u16("n").map_err(malformed)?);
                let mut ids = Vec::with_capacity(n);
                for _ in 0..n {
                    ids.push(r.array("id").map_err(malformed)?);
                }
                Self::Ack(ids)
            }
            _ => return Err(NetError::Malformed("reply")),
        };
        r.end("reply").map_err(malformed)?;
        Ok(reply)
    }

    /// The refusal as an error, if this is one.
    ///
    /// # Errors
    /// [`NetError::Refused`].
    pub fn ok(self) -> Result<Self, NetError> {
        match self {
            Self::Refused(why) => Err(NetError::Refused(why)),
            other => Ok(other),
        }
    }
}
