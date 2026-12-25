// SPDX-License-Identifier: AGPL-3.0-only
//! The bridge between the web view of the phone app and its native part
//! (ADR 0150). The web view has no direct ways to other devices, the native
//! part has. So the network runs there, and everything above it – who a
//! peer is, letters, encryption, the store – stays where it was: [`app`] is
//! one more [`crate::Transport`], and each of its byte streams is carried
//! over to a stream of the real network.
//!
//! What crosses are **batches**: a number that counts up from 0, then
//! [`Frame`]s, each with its length. Both sides read them as if a stranger
//! had written them; a batch that does not hold ends the bridge, and the app
//! goes on over relays.
//!
//! **Nobody fills the other's memory.** A stream carries only as many bytes
//! as its reader has room for ([`WINDOW`]); the reader says so with
//! [`Frame::Credit`] once it takes the stream, and again as it reads.

pub mod app;
pub mod either;
pub mod streams;

use std::time::Duration;

use capita_chat::codec::{put_long, put_short, Reader};
use capita_chat::reach::{Hop, MAX_ADDRS};
use capita_chat::ChatError;
use tokio::sync::mpsc;

use crate::files::FileId;
use crate::transport::NetKey;
use crate::NetError;

/// Bytes of a stream that may wait for its reader.
pub const WINDOW: u32 = 256 * 1024;
/// Most bytes in one [`Frame::Data`].
pub const MAX_DATA: usize = 32 * 1024;
/// Most keys in one [`Frame::Friends`].
pub const MAX_KEYS: usize = 1000;
/// Largest frame.
pub const MAX_FRAME: usize = 40 * 1024;
/// Largest batch.
pub const MAX_BATCH: usize = 512 * 1024;
/// A batch is sent on when it has this many bytes.
const FULL: usize = 256 * 1024;
/// Ids the phone gives have this bit, ids the app gives do not.
pub const PHONES: u32 = 1 << 31;
/// The app says this often that it is still there.
pub const ALIVE: Duration = Duration::from_secs(25);

/// The secret of a network key; not written into any log.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub [u8; 32]);

impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Secret")
    }
}

/// One word over the bridge. "App" is the web view, "phone" the native
/// part. Networks, connections and streams have numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Both: still there. The phone answers the app's.
    Alive,
    /// Phone: how it is connected, and whether it passes files on now.
    State {
        /// Wi-Fi (or cable) that costs nothing by the byte.
        wifi: bool,
        /// On power.
        power: bool,
        /// Passing files on at this moment.
        passing: bool,
    },
    /// App: a network for the chat, please, with direct ways. The phone has
    /// one at a time; an older one ends.
    Open {
        /// Its number.
        net: u32,
        /// The secret of the network key.
        secret: Secret,
        /// The relays to wait at.
        relays: Vec<String>,
    },
    /// Phone: here it is, and there it waits.
    Opened {
        /// The network.
        net: u32,
        /// Its key and relays.
        hop: Hop,
    },
    /// Both: the network is closed.
    Shut {
        /// The network.
        net: u32,
    },
    /// App: [`crate::Transport::friends`].
    Friends {
        /// The network.
        net: u32,
        /// All of them.
        keys: Vec<NetKey>,
    },
    /// App: [`crate::Transport::host`].
    Host {
        /// The network.
        net: u32,
        /// The host.
        key: NetKey,
        /// Or not any more.
        on: bool,
    },
    /// App: [`crate::Transport::learn`].
    Learn {
        /// The network.
        net: u32,
        /// Where a key may be found.
        hop: Hop,
    },
    /// Phone: a stranger was turned away; the mailbox may have a letter.
    Knock {
        /// The network.
        net: u32,
    },
    /// App: connect to somebody.
    Dial {
        /// The network.
        net: u32,
        /// The number of the new connection.
        conn: u32,
        /// To whom.
        hop: Hop,
    },
    /// Phone: connected.
    Connected {
        /// The connection.
        conn: u32,
        /// Through a relay so far.
        relayed: bool,
    },
    /// Phone: somebody connected to this device.
    Incoming {
        /// The network.
        net: u32,
        /// The number of the new connection.
        conn: u32,
        /// Their key, proven.
        key: NetKey,
        /// Through a relay so far.
        relayed: bool,
    },
    /// Phone: the way of a connection changed.
    Path {
        /// The connection.
        conn: u32,
        /// Through a relay now.
        relayed: bool,
    },
    /// Both: the connection is closed, or did not come about.
    Closed {
        /// The connection.
        conn: u32,
    },
    /// Both: a new stream of a connection.
    Stream {
        /// The connection.
        conn: u32,
        /// The number of the new stream.
        stream: u32,
    },
    /// Both: this many more bytes may come.
    Credit {
        /// The stream.
        stream: u32,
        /// How many.
        bytes: u32,
    },
    /// Both: bytes of a stream.
    Data {
        /// The stream.
        stream: u32,
        /// 1 to [`MAX_DATA`].
        bytes: Vec<u8>,
    },
    /// Both: nothing more comes.
    End {
        /// The stream.
        stream: u32,
    },
    /// Both: nobody reads any more.
    Stop {
        /// The stream.
        stream: u32,
    },
    /// App: pass files on (while on Wi-Fi and power), or not any more.
    PassOn {
        /// Whether the owner wants it.
        on: bool,
        /// The hosts that are told.
        hosts: Vec<Hop>,
    },
    /// App: load a file into the store of files for passing on.
    Load {
        /// The file.
        id: FileId,
        /// How large it is, as the offer says.
        bytes: u64,
        /// Hosts that keep it.
        hosts: Vec<Hop>,
    },
    /// Phone: the file is there, or not (what came stays).
    Loaded {
        /// The file.
        id: FileId,
        /// Whether all of it is there.
        there: bool,
    },
}

fn malformed(_: ChatError) -> NetError {
    NetError::Malformed("bridge")
}

fn put_hop(out: &mut Vec<u8>, hop: &Hop) -> Result<(), ChatError> {
    hop.valid()?;
    out.extend_from_slice(&hop.key);
    put_texts(out, &hop.relays)?;
    put_texts(out, &hop.direct)
}

fn put_texts(out: &mut Vec<u8>, texts: &[String]) -> Result<(), ChatError> {
    let n = u8::try_from(texts.len()).map_err(|_| ChatError::Malformed("too many addresses"))?;
    out.push(n);
    texts
        .iter()
        .try_for_each(|t| put_short(out, t.as_bytes(), "address"))
}

fn texts(r: &mut Reader<'_>) -> Result<Vec<String>, ChatError> {
    let n = usize::from(r.u8("addresses")?);
    if n > MAX_ADDRS {
        return Err(ChatError::Malformed("too many addresses"));
    }
    (0..n)
        .map(|_| {
            let text = r.short("address")?.to_vec();
            String::from_utf8(text).map_err(|_| ChatError::Malformed("address"))
        })
        .collect()
}

fn hop(r: &mut Reader<'_>) -> Result<Hop, ChatError> {
    let hop = Hop {
        key: r.array("network key")?,
        relays: texts(r)?,
        direct: texts(r)?,
    };
    hop.valid()?;
    Ok(hop)
}

fn put_hops(out: &mut Vec<u8>, hops: &[Hop]) -> Result<(), ChatError> {
    if hops.len() > MAX_ADDRS {
        return Err(ChatError::Malformed("too many hosts"));
    }
    let n = u8::try_from(hops.len()).map_err(|_| ChatError::Malformed("too many hosts"))?;
    out.push(n);
    hops.iter().try_for_each(|h| put_hop(out, h))
}

fn hops(r: &mut Reader<'_>) -> Result<Vec<Hop>, ChatError> {
    let n = usize::from(r.u8("hosts")?);
    if n > MAX_ADDRS {
        return Err(ChatError::Malformed("too many hosts"));
    }
    (0..n).map(|_| hop(r)).collect()
}

fn flag(r: &mut Reader<'_>) -> Result<bool, ChatError> {
    match r.u8("yes or no")? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ChatError::Malformed("yes or no")),
    }
}

impl Frame {
    /// The frame as bytes.
    ///
    /// # Errors
    /// Parts too long or too many.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NetError> {
        let mut out = Vec::with_capacity(64);
        self.put(&mut out).map_err(malformed)?;
        if out.len() > MAX_FRAME {
            return Err(NetError::TooLarge);
        }
        Ok(out)
    }

    fn put(&self, out: &mut Vec<u8>) -> Result<(), ChatError> {
        fn head(out: &mut Vec<u8>, tag: u8, ids: &[u32]) {
            out.push(tag);
            ids.iter()
                .for_each(|id| out.extend_from_slice(&id.to_le_bytes()));
        }
        match self {
            Self::Alive => head(out, 1, &[]),
            Self::State {
                wifi,
                power,
                passing,
            } => {
                head(out, 2, &[]);
                out.extend([wifi, power, passing].map(|b| u8::from(*b)));
            }
            Self::Open {
                net,
                secret,
                relays,
            } => {
                head(out, 3, &[*net]);
                out.extend_from_slice(&secret.0);
                put_texts(out, relays)?;
            }
            Self::Opened { net, hop } => {
                head(out, 4, &[*net]);
                put_hop(out, hop)?;
            }
            Self::Shut { net } => head(out, 5, &[*net]),
            Self::Friends { net, keys } => {
                head(out, 6, &[*net]);
                put_long(out, keys.as_flattened(), "friends")?;
            }
            Self::Host { net, key, on } => {
                head(out, 7, &[*net]);
                out.extend_from_slice(key);
                out.push(u8::from(*on));
            }
            Self::Learn { net, hop } => {
                head(out, 8, &[*net]);
                put_hop(out, hop)?;
            }
            Self::Knock { net } => head(out, 9, &[*net]),
            Self::Dial { net, conn, hop } => {
                head(out, 10, &[*net, *conn]);
                put_hop(out, hop)?;
            }
            Self::Connected { conn, relayed } => {
                head(out, 11, &[*conn]);
                out.push(u8::from(*relayed));
            }
            Self::Incoming {
                net,
                conn,
                key,
                relayed,
            } => {
                head(out, 12, &[*net, *conn]);
                out.extend_from_slice(key);
                out.push(u8::from(*relayed));
            }
            Self::Path { conn, relayed } => {
                head(out, 13, &[*conn]);
                out.push(u8::from(*relayed));
            }
            Self::Closed { conn } => head(out, 14, &[*conn]),
            Self::Stream { conn, stream } => head(out, 15, &[*conn, *stream]),
            Self::Credit { stream, bytes } => head(out, 16, &[*stream, *bytes]),
            Self::Data { stream, bytes } => {
                head(out, 17, &[*stream]);
                if bytes.is_empty() || bytes.len() > MAX_DATA {
                    return Err(ChatError::Malformed("data"));
                }
                out.extend_from_slice(bytes);
            }
            Self::End { stream } => head(out, 18, &[*stream]),
            Self::Stop { stream } => head(out, 19, &[*stream]),
            Self::PassOn { on, hosts } => {
                head(out, 20, &[]);
                out.push(u8::from(*on));
                put_hops(out, hosts)?;
            }
            Self::Load { id, bytes, hosts } => {
                head(out, 21, &[]);
                out.extend_from_slice(id);
                out.extend_from_slice(&bytes.to_le_bytes());
                put_hops(out, hosts)?;
            }
            Self::Loaded { id, there } => {
                head(out, 22, &[]);
                out.extend_from_slice(id);
                out.push(u8::from(*there));
            }
        }
        Ok(())
    }

    /// Reads what [`Frame::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no frame.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() > MAX_FRAME {
            return Err(NetError::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let frame = Self::take(&mut r).map_err(malformed)?;
        r.end("frame").map_err(malformed)?;
        Ok(frame)
    }

    fn take(r: &mut Reader<'_>) -> Result<Self, ChatError> {
        let tag = r.u8("frame")?;
        let id = |r: &mut Reader<'_>| r.u32("number");
        Ok(match tag {
            1 => Self::Alive,
            2 => Self::State {
                wifi: flag(r)?,
                power: flag(r)?,
                passing: flag(r)?,
            },
            3 => Self::Open {
                net: id(r)?,
                secret: Secret(r.array("secret")?),
                relays: {
                    let relays = texts(r)?;
                    let as_hop = Hop {
                        relays,
                        ..Hop::key([0; 32])
                    };
                    as_hop.valid()?;
                    as_hop.relays
                },
            },
            4 => Self::Opened {
                net: id(r)?,
                hop: hop(r)?,
            },
            5 => Self::Shut { net: id(r)? },
            6 => Self::Friends {
                net: id(r)?,
                keys: {
                    let (keys, rest) = r.long("friends")?.as_chunks::<32>();
                    if !rest.is_empty() || keys.len() > MAX_KEYS {
                        return Err(ChatError::Malformed("friends"));
                    }
                    keys.to_vec()
                },
            },
            7 => Self::Host {
                net: id(r)?,
                key: r.array("host")?,
                on: flag(r)?,
            },
            8 => Self::Learn {
                net: id(r)?,
                hop: hop(r)?,
            },
            9 => Self::Knock { net: id(r)? },
            10 => Self::Dial {
                net: id(r)?,
                conn: id(r)?,
                hop: hop(r)?,
            },
            11 => Self::Connected {
                conn: id(r)?,
                relayed: flag(r)?,
            },
            12 => Self::Incoming {
                net: id(r)?,
                conn: id(r)?,
                key: r.array("network key")?,
                relayed: flag(r)?,
            },
            13 => Self::Path {
                conn: id(r)?,
                relayed: flag(r)?,
            },
            14 => Self::Closed { conn: id(r)? },
            15 => Self::Stream {
                conn: id(r)?,
                stream: id(r)?,
            },
            16 => Self::Credit {
                stream: id(r)?,
                bytes: id(r)?,
            },
            17 => Self::Data {
                stream: id(r)?,
                bytes: {
                    let bytes = r.take(r.remaining(), "data")?;
                    if bytes.is_empty() || bytes.len() > MAX_DATA {
                        return Err(ChatError::Malformed("data"));
                    }
                    bytes.to_vec()
                },
            },
            18 => Self::End { stream: id(r)? },
            19 => Self::Stop { stream: id(r)? },
            20 => Self::PassOn {
                on: flag(r)?,
                hosts: hops(r)?,
            },
            21 => Self::Load {
                id: r.array("file")?,
                bytes: u64::from_le_bytes(r.array("size")?),
                hosts: hops(r)?,
            },
            22 => Self::Loaded {
                id: r.array("file")?,
                there: flag(r)?,
            },
            _ => return Err(ChatError::Malformed("frame")),
        })
    }
}

/// Reads a batch: its number and its frames.
///
/// # Errors
/// Bytes that are no batch. Nothing of it counts then.
pub fn read_batch(bytes: &[u8]) -> Result<(u32, Vec<Frame>), NetError> {
    if bytes.len() > MAX_BATCH {
        return Err(NetError::TooLarge);
    }
    let mut r = Reader::new(bytes);
    let number = r.u32("batch").map_err(malformed)?;
    let mut frames = Vec::new();
    while r.remaining() > 0 {
        frames.push(Frame::from_bytes(r.long("frame").map_err(malformed)?)?);
    }
    Ok((number, frames))
}

/// Counts the batches that arrive: none is lost, doubled or late.
#[derive(Debug, Default)]
pub struct Counter(u32);

impl Counter {
    /// Reads the next batch.
    ///
    /// # Errors
    /// No batch, or not the next one.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, NetError> {
        let (number, frames) = read_batch(bytes)?;
        if number != self.0 {
            return Err(NetError::Malformed("order of the bridge"));
        }
        self.0 = self.0.wrapping_add(1);
        Ok(frames)
    }
}

/// What one side says, collected into batches.
#[derive(Debug)]
pub struct Outbox {
    number: u32,
    frames: mpsc::UnboundedReceiver<Frame>,
    alive: Option<Duration>,
}

impl Outbox {
    /// Collects what comes from `frames`; says [`Frame::Alive`] after
    /// `alive` without a word.
    #[must_use]
    pub fn new(frames: mpsc::UnboundedReceiver<Frame>, alive: Option<Duration>) -> Self {
        Self {
            number: 0,
            frames,
            alive,
        }
    }

    /// The next batch, with everything that waits; `None` when the side is
    /// closed.
    pub async fn next(&mut self) -> Option<Vec<u8>> {
        let mut first = match self.alive {
            Some(after) => match n0_future::time::timeout(after, self.frames.recv()).await {
                Ok(frame) => frame?,
                Err(_) => Frame::Alive,
            },
            None => self.frames.recv().await?,
        };
        let mut batch = self.number.to_le_bytes().to_vec();
        self.number = self.number.wrapping_add(1);
        loop {
            match first.to_bytes() {
                Ok(bytes) => {
                    // At most MAX_FRAME, which fits.
                    let _ = put_long(&mut batch, &bytes, "frame");
                }
                Err(e) => tracing::debug!("a frame that cannot be said: {e}"),
            }
            if batch.len() >= FULL {
                break;
            }
            match self.frames.try_recv() {
                Ok(next) => first = next,
                Err(_) => break,
            }
        }
        Some(batch)
    }
}
