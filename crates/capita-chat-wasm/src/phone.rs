// SPDX-License-Identifier: AGPL-3.0-only
//! The doors.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use capita_chat::cert::ChatCert;
use capita_chat::chain::Trusted;
use capita_chat::message::CallStep;
use capita_chat::name::NameCard;
use capita_chat::quota::Limits;
use capita_chat::reach::Hop;
use capita_chat::room::RoomKind;
use capita_chat::Denied;
use capita_chat_app::book::{Entries, InRoom};
use capita_chat_app::chat::{Keep, News, Refused, Save, Stands, Status};
use capita_chat_app::code::{hex, key};
use capita_chat_app::ratings::Rules as Ratings;
use capita_chat_app::rooms::Guest;
use capita_chat_app::{Chat, ChatRules, Code, RoomCode};
use capita_chat_net::bridge::app::{BridgeTransport, Line};
use capita_chat_net::bridge::either::Either;
use capita_chat_net::check::{system_clock, Checker};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::live::{read_trusted, LiveChain, ReadRules, Source};
use capita_chat_net::node::NodeConfig;
use capita_chat_net::transport::{BoxFuture, Transport as _};
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::DecodeAll as _;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

/// How long to wait for a relay when the phone goes on the network.
const RELAY: Duration = Duration::from_secs(8);

// ------------------------------------------------------------ errors

fn error(code: &str, more: &str) -> JsValue {
    let e = js_sys::Error::new(&if more.is_empty() {
        format!("chat: {code}")
    } else {
        format!("chat: {code}: {more}")
    });
    let _ = Reflect::set(&e, &"code".into(), &code.into());
    e.into()
}

pub(crate) fn refused(why: Refused) -> JsValue {
    let denied = |d: &Denied| match d {
        Denied::UnknownAccount | Denied::NotVerified => "not-verified",
        Denied::Verified => "verified",
        Denied::Minor => "minor",
        Denied::Inactive => "inactive",
        Denied::SecondAccount => "second",
        Denied::PostingBan { .. } | Denied::SocialBan { .. } => "banned",
    };
    let code = match &why {
        Refused::SignIn => "sign-in",
        Refused::Me(d) => return error(&format!("me-{}", denied(d)), ""),
        Refused::Them(d) => return error(&format!("them-{}", denied(d)), ""),
        Refused::Later => "later",
        Refused::Offline => "offline",
        Refused::NotFound => "not-found",
        Refused::Myself => "myself",
        Refused::Known => "known",
        Refused::Unknown => "unknown",
        Refused::TooOld => "too-old",
        Refused::Text => "text",
        Refused::Full => "full",
        Refused::Stranger => "stranger",
        Refused::Over => "over",
        Refused::Enough => "enough",
        Refused::NotKept => "not-kept",
        Refused::Other(more) => return error("other", more),
    };
    error(code, "")
}

pub(crate) fn bad(what: &str) -> JsValue {
    error("other", what)
}

pub(crate) fn id(text: &str) -> Result<[u8; 32], JsValue> {
    key(text).ok_or_else(|| bad("not a key"))
}

fn unhex(text: &str) -> Result<Vec<u8>, JsValue> {
    let digit = |b: u8| char::from(b).to_digit(16);
    text.as_bytes()
        .chunks(2)
        .map(|pair| match *pair {
            [a, b] => u8::try_from(digit(a)?.checked_mul(16)?.checked_add(digit(b)?)?).ok(),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(|| bad("not hex"))
}

// ------------------------------------------------------------ JavaScript as a store and a chain

// A promise lives on the page's one thread and cannot be sent to another;
// the chat's tasks may be sent. So each question goes over a channel to a
// task that holds the JavaScript function.

pub(crate) async fn call(f: &Function, arg: &JsValue) -> Result<JsValue, JsValue> {
    let answer = f.call1(&JsValue::NULL, arg)?;
    JsFuture::from(Promise::resolve(&answer)).await
}

type Answer = Result<Option<Vec<u8>>, String>;

/// The chain, read through `read(address) -> Promise<Uint8Array | null>`.
pub(crate) struct JsChain(mpsc::UnboundedSender<(Vec<u8>, oneshot::Sender<Answer>)>);

impl JsChain {
    pub(crate) fn new(read: Function) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<(Vec<u8>, oneshot::Sender<Answer>)>();
        spawn_local(async move {
            while let Some((address, answer)) = rx.recv().await {
                let read = read.clone();
                spawn_local(async move {
                    let got = call(&read, &Uint8Array::from(address.as_slice()).into()).await;
                    let _ = answer.send(match got {
                        Ok(v) if v.is_null() || v.is_undefined() => Ok(None),
                        Ok(v) => Ok(Some(Uint8Array::new(&v).to_vec())),
                        Err(_) => Err("the app could not read the chain".into()),
                    });
                });
            }
        });
        Self(tx)
    }
}

impl Source for JsChain {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Answer> {
        let (tx, rx) = oneshot::channel();
        let sent = self.0.send((address, tx)).is_ok();
        Box::pin(async move {
            if !sent {
                return Err("closed".into());
            }
            rx.await.unwrap_or_else(|_| Err("closed".into()))
        })
    }
}

/// The store, written through `keep({ put, drop, news }) -> Promise<true>`;
/// one step after the other.
struct JsStore(mpsc::UnboundedSender<(Save, oneshot::Sender<bool>)>);

impl JsStore {
    fn new(keep: Function) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<(Save, oneshot::Sender<bool>)>();
        spawn_local(async move {
            while let Some((save, answer)) = rx.recv().await {
                let kept = match step(&save) {
                    Ok(step) => call(&keep, &step).await.is_ok_and(|v| v == JsValue::TRUE),
                    Err(_) => false,
                };
                let _ = answer.send(kept);
            }
        });
        Self(tx)
    }
}

impl Keep for JsStore {
    fn keep(&self, save: Save) -> BoxFuture<bool> {
        let (tx, rx) = oneshot::channel();
        let sent = self.0.send((save, tx)).is_ok();
        Box::pin(async move { sent && rx.await.unwrap_or(false) })
    }
}

fn status(s: Status) -> &'static str {
    match s {
        Status::Waiting => "waiting",
        Status::Quota => "quota",
        Status::Left => "left",
        Status::Delivered => "delivered",
        Status::Refused => "refused",
        Status::Received => "received",
        Status::Unreadable => "unreadable",
    }
}

fn news(n: &News) -> Value {
    match n {
        News::Message(m) => json!({
            "message": {
                "chat": hex(&m.chat),
                "from": m.from.as_ref().map(|f| json!({
                    "phone": hex(&f.phone),
                    "name": f.name,
                    "named": f.named,
                    "verified": f.verified,
                })),
                "id": hex(&m.id),
                "mine": m.mine,
                "at": m.at,
                "parent": m.parent.map(|p| hex(&p)),
                "text": m.text,
                "call": m.call,
                "status": status(m.status),
            }
        }),
        News::Mark { id, status: s } => json!({ "mark": hex(id), "status": status(*s) }),
        News::Gone(chat) => json!({ "gone": hex(chat) }),
        News::Call {
            chat,
            ring,
            at,
            age,
            step,
        } => {
            let (what, text) = match step {
                CallStep::Ring(text) => ("ring", text.as_str()),
                CallStep::Answer(_, text) => ("answer", text.as_str()),
                CallStep::End(_) => ("end", ""),
            };
            json!({ "call": hex(ring), "chat": hex(chat), "what": what, "text": text, "at": at, "age": age })
        }
    }
}

/// A step as the app keeps it: keys as hex, values as bytes, news as JSON.
fn step(save: &Save) -> Result<JsValue, JsValue> {
    let put = Array::new();
    for (k, v) in &save.put {
        put.push(&Array::of2(
            &hex(k).into(),
            &Uint8Array::from(v.as_slice()).into(),
        ));
    }
    let drop: Array = save.drop.iter().map(|k| JsValue::from(hex(k))).collect();
    let list: Value = save.news.iter().map(news).collect();
    let out = Object::new();
    Reflect::set(&out, &"put".into(), &put)?;
    Reflect::set(&out, &"drop".into(), &drop)?;
    Reflect::set(&out, &"news".into(), &list.to_string().into())?;
    Ok(out.into())
}

// ------------------------------------------------------------ settings

/// Whose signatures count, as text the app keeps for when the chain cannot
/// be read at start.
#[derive(Serialize, Deserialize)]
struct TrustedText {
    parties: Vec<String>,
    origins: Vec<String>,
    issuers: Vec<String>,
}

/// Reads from the chain whose signatures count.
///
/// # Errors
/// `later`: the chain cannot be read.
#[wasm_bindgen]
pub async fn trusted(read: Function) -> Result<String, JsValue> {
    let t = read_trusted(&JsChain::new(read))
        .await
        .map_err(|_| refused(Refused::Later))?;
    serde_json::to_string(&TrustedText {
        parties: t.relying_parties.iter().map(|p| hex(p)).collect(),
        origins: t.origins.iter().map(|o| hex(o)).collect(),
        issuers: t.issuers.iter().map(|i| hex(i)).collect(),
    })
    .map_err(|e| bad(&e.to_string()))
}

/// The rules' values the chat needs (`rules/alpha.toml`, `chat.*`; the app
/// takes them from `features/chat/rules.js`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rules {
    cert_days: u32,
    messages_per_day: u32,
    unverified_messages_per_day: u32,
    unverified_asking: usize,
    room_members: usize,
    posts_per_day: u32,
    mailbox_item_bytes: u32,
    forum_keep_days: u32,
    chain_fresh_secs: u32,
    chain_stale_secs: u32,
    document_level: u8,
    adult_age: u8,
    ratings: RatingRules,
}

/// `ratings.*` (ADR 0173).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RatingRules {
    on: bool,
    kinds: Vec<String>,
    period_secs: u64,
    open_secs: u64,
    per_day: u32,
    per_writer: u16,
    per_row: u16,
    fewest_writers: u16,
}

impl RatingRules {
    fn on_phone(&self) -> Result<Option<Ratings>, JsValue> {
        if !self.on {
            return Ok(None);
        }
        let kinds = u8::try_from(self.kinds.len()).map_err(|_| bad("ratings"))?;
        Ok(Some(Ratings {
            kinds,
            period_secs: self.period_secs,
            open_secs: self.open_secs,
            per_day: self.per_day,
            per_writer: self.per_writer,
            per_row: self.per_row,
            fewest_writers: self.fewest_writers,
        }))
    }
}

/// Where the network is (`GET /v1/info` of the identity service, `chat`).
#[derive(Deserialize)]
struct Place {
    relays: Vec<String>,
    mailbox: MailboxText,
}

#[derive(Deserialize)]
struct MailboxText {
    key: String,
    relays: Vec<String>,
}

/// The native part's network, or the page's own: only through relays.
type Net = Either<BridgeTransport, IrohTransport>;

// ------------------------------------------------------------ the phone

/// One phone's chat.
#[wasm_bindgen]
pub struct ChatPhone {
    chat: Chat<Net, LiveChain>,
    draft: RefCell<Option<ChatCert>>,
    native: RefCell<Option<BridgeTransport>>,
}

#[wasm_bindgen]
impl ChatPhone {
    /// Opens the chat: `audience` (hex) of the chain, `trusted` from
    /// [`trusted`], `rules` as JSON, `entries` as `[[key hex, bytes], …]`
    /// from the phone's store, and the two functions.
    ///
    /// # Errors
    /// What was kept is damaged; settings that are none.
    pub async fn open(
        audience: String,
        trusted: String,
        rules: String,
        entries: Array,
        read: Function,
        keep: Function,
    ) -> Result<ChatPhone, JsValue> {
        let trusted: TrustedText =
            serde_json::from_str(&trusted).map_err(|e| bad(&e.to_string()))?;
        let rules: Rules = serde_json::from_str(&rules).map_err(|e| bad(&e.to_string()))?;
        let ids = |list: &[String]| list.iter().map(|x| id(x)).collect::<Result<Vec<_>, _>>();
        let clock = system_clock();
        let checker = Checker {
            chain: Arc::new(LiveChain::new(
                Arc::new(JsChain::new(read)),
                clock.clone(),
                ReadRules {
                    fresh_secs: rules.chain_fresh_secs,
                    stale_secs: rules.chain_stale_secs,
                    document_level: rules.document_level,
                    adult_age: rules.adult_age,
                },
            )),
            audience: Audience(id(audience.trim_start_matches("0x"))?),
            // Until the chain is read; from then on what it says.
            trusted: Arc::new(Trusted {
                relying_parties: ids(&trusted.parties)?,
                origins: trusted
                    .origins
                    .iter()
                    .map(|o| unhex(o))
                    .collect::<Result<_, _>>()?,
                issuers: ids(&trusted.issuers)?,
            }),
            cert_days: rules.cert_days,
            clock,
        };
        let mut config = NodeConfig::new(
            rules.mailbox_item_bytes,
            Limits {
                messages_per_day: rules.messages_per_day,
                unverified_messages_per_day: rules.unverified_messages_per_day,
                posts_per_day: rules.posts_per_day,
            },
        );
        config.forum_keep_days = rules.forum_keep_days;
        let mut kept = Entries::new();
        for pair in entries.iter() {
            let pair: Array = pair.dyn_into().map_err(|_| bad("entries"))?;
            let k = pair.get(0).as_string().ok_or_else(|| bad("entries"))?;
            kept.insert(unhex(&k)?, Uint8Array::new(&pair.get(1)).to_vec());
        }
        let on_phone = ChatRules {
            unverified_asking: rules.unverified_asking,
            room_members: rules.room_members,
            ratings: rules.ratings.on_phone()?,
        };
        let store = Box::new(JsStore::new(keep));
        let chat = Chat::open(kept, checker, config, on_phone, store)
            .await
            .map_err(refused)?;
        Ok(Self {
            chat,
            draft: RefCell::new(None),
            native: RefCell::new(None),
        })
    }

    /// What the money key `signer` (its bytes, `keys.js` `keyBytes`) of
    /// `account` is to sign so that this phone may chat: 32 bytes.
    ///
    /// # Errors
    /// Keys that are none.
    pub async fn draft(&self, account: String, signer: Vec<u8>) -> Result<Vec<u8>, JsValue> {
        let signer =
            DeviceKey::decode_all(&mut signer.as_slice()).map_err(|_| bad("not a money key"))?;
        let (cert, challenge) = self
            .chat
            .draft(id(&account)?, signer)
            .await
            .map_err(refused)?;
        *self.draft.borrow_mut() = Some(cert);
        Ok(challenge.to_vec())
    }

    /// Signs in with the proof over [`ChatPhone::draft`] (`keys.js`
    /// `proofBytes`), the name card (hex), if there is one, and what the
    /// owner calls themselves (without it, what they said before stays).
    ///
    /// # Errors
    /// `me-…`: the account may not write; `later`: the chain cannot be read.
    #[wasm_bindgen(js_name = signIn)]
    pub async fn sign_in(
        &self,
        proof: Vec<u8>,
        name: Option<String>,
        chosen: Option<String>,
    ) -> Result<(), JsValue> {
        let cert = self
            .draft
            .borrow_mut()
            .take()
            .ok_or_else(|| bad("nothing to sign"))?;
        let proof = Proof::decode_all(&mut proof.as_slice()).map_err(|_| bad("not a proof"))?;
        let name = match name {
            Some(n) => NameCard::from_bytes(&unhex(&n)?).ok(),
            None => None,
        };
        self.chat
            .sign_in(cert, proof, name, chosen)
            .await
            .map_err(refused)
    }

    /// Changes what the owner calls themselves.
    ///
    /// # Errors
    /// `text`, `sign-in`.
    pub async fn rename(&self, name: String) -> Result<(), JsValue> {
        self.chat.rename(&name).await.map_err(refused)
    }

    /// Whether only verified people may ask for a chat.
    ///
    /// # Errors
    /// `not-kept`.
    #[wasm_bindgen(js_name = onlyVerified)]
    pub async fn only_verified(&self, only: bool) -> Result<(), JsValue> {
        self.chat.only_verified(only).await.map_err(refused)
    }

    /// Goes on the network. `place`: JSON `{ relays, mailbox: { key, relays } }`.
    /// `line`: the phone's native part, for direct ways (ADR 0150); without
    /// it the page's own network, only through relays.
    ///
    /// # Errors
    /// `sign-in`; `offline`.
    #[wasm_bindgen(js_name = goOnline)]
    pub async fn go_online(&self, place: String, line: Option<NativeLine>) -> Result<(), JsValue> {
        let place: Place = serde_json::from_str(&place).map_err(|e| bad(&e.to_string()))?;
        let mailbox = Hop {
            key: id(&place.mailbox.key)?,
            relays: place.mailbox.relays,
            direct: Vec::new(),
        };
        mailbox.valid().map_err(|e| bad(&e.to_string()))?;
        let secret = self.chat.network_secret().await;
        self.native.replace(None);
        if let Some(line) = line {
            let native = line.0.open(secret, place.relays).await;
            let native = native.map_err(|e| refused(e.into()))?;
            self.native.replace(Some(native.clone()));
            let hop = native.hop();
            let online = self.chat.go_online(Either::A(native), hop, mailbox).await;
            if online.is_err() {
                self.native.replace(None);
            }
            return online.map_err(refused);
        }
        let transport = IrohTransport::bind(IrohConfig {
            secret,
            relays: place.relays.clone(),
            direct: false,
            publish_direct: false,
            ..IrohConfig::default()
        })
        .await
        .map_err(|e| refused(e.into()))?;
        transport.online(RELAY).await;
        // Where this phone waits: at the relays it was given, also when none
        // was reached yet.
        let mut hop = transport.hop();
        if hop.relays.is_empty() {
            hop.relays = place.relays;
        }
        self.chat
            .go_online(Either::B(transport), hop, mailbox)
            .await
            .map_err(refused)
    }

    /// Whether the native part's network is still there; without one there is
    /// nothing to lose.
    #[wasm_bindgen(js_name = isUp)]
    pub fn is_up(&self) -> bool {
        (self.native.borrow().as_ref()).is_none_or(BridgeTransport::is_up)
    }

    /// Waits until the native part turned a stranger away: their letter comes
    /// to the mailbox next. `false`: there is no native part (any more).
    pub async fn knocked(&self) -> bool {
        let native = self.native.borrow().clone();
        match native {
            Some(native) => native.knocked().await,
            None => false,
        }
    }

    /// The regular round: fetches and sends. Answers how many letters came.
    ///
    /// # Errors
    /// `offline`, `sign-in`, `later`.
    pub async fn tick(&self) -> Result<usize, JsValue> {
        self.chat.tick().await.map_err(refused)
    }

    /// Leaves the network.
    #[wasm_bindgen(js_name = goOffline)]
    pub async fn go_offline(&self) {
        self.chat.go_offline().await;
        self.native.replace(None);
    }

    /// This phone, as JSON: `{ account, name, chosen, verified,
    /// onlyVerified, untilDay, today, code }`.
    ///
    /// # Errors
    /// Never in practice.
    pub async fn myself(&self) -> Result<String, JsValue> {
        let me = self.chat.myself().await.map_err(refused)?;
        Ok(json!({
            "account": me.account.map(|a| hex(&a)),
            "name": me.name,
            "chosen": me.chosen,
            "verified": me.verified,
            "onlyVerified": me.only_verified,
            "untilDay": me.until_day,
            "today": me.today,
            "code": me.code.map(|c| c.text()),
        })
        .to_string())
    }

    /// Whom the phone knows, as JSON: `[{ chat, account, name, named,
    /// verified, stands: "asked" | "asking" | "open", again }]`.
    pub async fn people(&self) -> String {
        let list: Value = self
            .chat
            .people()
            .await
            .into_iter()
            .map(|p| {
                json!({
                    "chat": hex(&p.chat),
                    "account": hex(&p.account),
                    "name": p.name,
                    "named": p.named,
                    "verified": p.verified,
                    "stands": match p.stands {
                        Stands::Asked => "asked",
                        Stands::Asking => "asking",
                        Stands::Open => "open",
                    },
                    "again": p.again,
                })
            })
            .collect();
        list.to_string()
    }

    /// Asks the member of a code for a chat.
    ///
    /// # Errors
    /// `not-a-code`, `myself`, `known`, `them-…`, `not-found`, `offline` …
    pub async fn ask(&self, code: String) -> Result<(), JsValue> {
        let code = Code::parse(&code).ok_or_else(|| error("not-a-code", ""))?;
        self.chat.ask(&code).await.map_err(refused)
    }

    /// The rooms this phone knows, as JSON: `[{ chat, title, kind: "all" |
    /// "verified" | "unverified", mine, stands: "asked" | "open" | "over",
    /// code, guests: [{ phone, account, name, named, verified }], asking }]`.
    pub async fn rooms(&self) -> String {
        let guests = |list: &[Guest]| -> Value {
            let one = |g: &Guest| {
                json!({
                    "phone": hex(&g.phone),
                    "account": hex(&g.account),
                    "name": g.name,
                    "named": g.named,
                    "verified": g.verified,
                })
            };
            list.iter().map(one).collect()
        };
        let list: Value = self
            .chat
            .rooms()
            .await
            .into_iter()
            .map(|r| {
                json!({
                    "chat": hex(&r.id),
                    "title": r.title,
                    "kind": match r.kind {
                        RoomKind::All => "all",
                        RoomKind::Verified => "verified",
                        RoomKind::Unverified => "unverified",
                    },
                    "mine": r.mine,
                    "stands": match r.state {
                        InRoom::Asked => "asked",
                        InRoom::Open => "open",
                        InRoom::Over => "over",
                    },
                    "code": r.code.map(|c| c.text()),
                    "guests": guests(&r.guests),
                    "asking": guests(&r.asking),
                })
            })
            .collect();
        list.to_string()
    }

    /// Opens a room; `kind` as in [`ChatPhone::rooms`]. Answers its id.
    ///
    /// # Errors
    /// `text`: no title; `me-…`: the room is not for this account.
    #[wasm_bindgen(js_name = openRoom)]
    pub async fn open_room(&self, kind: String, title: String) -> Result<String, JsValue> {
        let kind = match kind.as_str() {
            "all" => RoomKind::All,
            "verified" => RoomKind::Verified,
            "unverified" => RoomKind::Unverified,
            _ => return Err(bad("not a kind of room")),
        };
        let opened = self.chat.open_room(kind, &title).await;
        opened.map(|r| hex(&r)).map_err(refused)
    }

    /// Asks to come into the room of a code. Answers its id.
    ///
    /// # Errors
    /// `not-a-code`, `known`, `me-…`, as [`ChatPhone::ask`].
    #[wasm_bindgen(js_name = askRoom)]
    pub async fn ask_room(&self, code: String) -> Result<String, JsValue> {
        let code = RoomCode::parse(&code).ok_or_else(|| error("not-a-code", ""))?;
        let asked = self.chat.ask_room(&code).await;
        asked.map(|r| hex(&r)).map_err(refused)
    }

    /// Lets the phone in that asked (opener only).
    ///
    /// # Errors
    /// `full`, `too-old`, `them-…`, `unknown`.
    #[wasm_bindgen(js_name = letIn)]
    pub async fn let_in(&self, room: String, phone: String) -> Result<(), JsValue> {
        let done = self.chat.let_in(&id(&room)?, &id(&phone)?).await;
        done.map_err(refused)
    }

    /// Does not let somebody in, or takes them out (opener only).
    ///
    /// # Errors
    /// `unknown`.
    #[wasm_bindgen(js_name = shutOut)]
    pub async fn shut_out(&self, room: String, phone: String) -> Result<(), JsValue> {
        let done = self.chat.shut_out(&id(&room)?, &id(&phone)?).await;
        done.map_err(refused)
    }

    /// Leaves a room and forgets it; the opener ends it for everybody.
    ///
    /// # Errors
    /// `unknown`.
    #[wasm_bindgen(js_name = leaveRoom)]
    pub async fn leave_room(&self, room: String) -> Result<(), JsValue> {
        self.chat.leave_room(&id(&room)?).await.map_err(refused)
    }

    /// Says yes to a request.
    ///
    /// # Errors
    /// `too-old`, `them-…`, `unknown` …
    pub async fn accept(&self, chat: String) -> Result<(), JsValue> {
        self.chat.accept(&id(&chat)?).await.map_err(refused)
    }

    /// Says no to a request; they are not told.
    ///
    /// # Errors
    /// `unknown`.
    pub async fn decline(&self, chat: String) -> Result<(), JsValue> {
        self.chat.decline(&id(&chat)?).await.map_err(refused)
    }

    /// Ends a chat or takes a request back.
    ///
    /// # Errors
    /// `unknown`.
    pub async fn forget(&self, chat: String) -> Result<(), JsValue> {
        self.chat.forget(&id(&chat)?).await.map_err(refused)
    }

    /// Writes a message; answers its id.
    ///
    /// # Errors
    /// `text`, `sign-in`, `me-…`, `unknown`, `later`, `not-kept`.
    pub async fn write(
        &self,
        chat: String,
        parent: Option<String>,
        text: String,
    ) -> Result<String, JsValue> {
        let parent = parent.map(|p| id(&p)).transpose()?;
        self.chat
            .write(&id(&chat)?, parent, &text)
            .await
            .map(|m| hex(&m))
            .map_err(refused)
    }

    /// Sends a step of a video call (ADR 0072): `what` is `ring`, `answer`
    /// or `end`, `ring` the call's id (not for `ring`), `text` the SDP (not
    /// for `end`). Answers the step's id; a ring's names the call.
    ///
    /// # Errors
    /// As [`ChatPhone::write`].
    pub async fn call(
        &self,
        chat: String,
        what: String,
        ring: Option<String>,
        text: Option<String>,
    ) -> Result<String, JsValue> {
        let ring = ring.map(|r| id(&r)).transpose()?;
        let step = match (what.as_str(), ring, text) {
            ("ring", None, Some(text)) => CallStep::Ring(text),
            ("answer", Some(ring), Some(text)) => CallStep::Answer(ring, text),
            ("end", Some(ring), None) => CallStep::End(ring),
            _ => return Err(bad("not a step of a call")),
        };
        let sent = self.chat.call(&id(&chat)?, step).await;
        sent.map(|m| hex(&m)).map_err(refused)
    }

    /// Rates a message of somebody else (ADR 0173): `kind` is the place in
    /// `ratings.kinds`, none takes the rating back. It stays on this phone.
    ///
    /// # Errors
    /// `unknown` (off, no such kind, not or no longer to be rated),
    /// `enough`, `me-not-verified`, `sign-in`, `later`, `not-kept`.
    pub async fn rate(&self, message: String, kind: Option<u8>) -> Result<(), JsValue> {
        self.chat.rate(&id(&message)?, kind).await.map_err(refused)
    }

    /// The messages that may be rated now, as JSON: `{ id: kind | null }`.
    pub async fn rated(&self) -> String {
        let all = self.chat.rated().await;
        let all: serde_json::Map<String, Value> =
            all.iter().map(|(m, kind)| (hex(m), json!(kind))).collect();
        Value::Object(all).to_string()
    }

    /// The report that is to be handed in now, as JSON `{ month, report }`
    /// (`report` as hex, for `ballot.wasm`'s `ratings`), or none.
    ///
    /// # Errors
    /// `not-kept`.
    #[wasm_bindgen(js_name = ratingsDue)]
    pub async fn ratings_due(&self) -> Result<Option<String>, JsValue> {
        let due = self.chat.ratings_due().await.map_err(refused)?;
        Ok(due.map(|due| {
            json!({ "month": due.month, "report": hex(&due.report.to_bytes()) }).to_string()
        }))
    }

    /// The report about `month` is on the ledger, or the ledger refused it
    /// for good.
    ///
    /// # Errors
    /// `not-kept`.
    #[wasm_bindgen(js_name = ratingsHandedIn)]
    pub async fn ratings_handed_in(&self, month: u32) -> Result<(), JsValue> {
        self.chat.ratings_handed_in(month).await.map_err(refused)
    }
}

// ------------------------------------------------------------ the native part

/// The line to the native network part of the phone app (ADR 0150). The page
/// carries batches of bytes both ways and does not look into them.
#[wasm_bindgen]
#[derive(Clone)]
pub struct NativeLine(Arc<Line>);

#[wasm_bindgen]
impl NativeLine {
    /// `send(bytes) -> Promise`: hands a batch to the native part. A promise
    /// that fails is the end of the line.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(send: Function) -> Self {
        let (line, mut outbox) = Line::new();
        let weak = Arc::downgrade(&line);
        spawn_local(async move {
            while let Some(batch) = outbox.next().await {
                let sent = call(&send, &Uint8Array::from(batch.as_slice()).into()).await;
                let Some(line) = weak.upgrade() else { break };
                if sent.is_err() {
                    line.give_up();
                }
                if line.is_broken() {
                    break;
                }
            }
        });
        Self(line)
    }

    /// The same line once more: what takes one keeps it.
    pub fn share(&self) -> NativeLine {
        self.clone()
    }

    /// A batch of the native part.
    pub fn heard(&self, batch: &[u8]) {
        self.0.heard(batch);
    }

    /// The native part is gone.
    #[wasm_bindgen(js_name = giveUp)]
    pub fn give_up(&self) {
        self.0.give_up();
    }

    /// Whether it is gone.
    #[wasm_bindgen(js_name = isBroken)]
    pub fn is_broken(&self) -> bool {
        self.0.is_broken()
    }

    /// What the phone said last, as JSON: `{ wifi, power, passing }`.
    pub fn state(&self) -> String {
        let s = self.0.state();
        json!({ "wifi": s.wifi, "power": s.power, "passing": s.passing }).to_string()
    }

    /// Passes files on while the phone is on Wi-Fi and power, or not any
    /// more. `hosts`: JSON `[{ key, relays }]`.
    ///
    /// # Errors
    /// Hosts that are none.
    #[wasm_bindgen(js_name = passOn)]
    pub fn pass_on(&self, on: bool, hosts: String) -> Result<(), JsValue> {
        self.0.pass_on(on, hops(&hosts)?);
        Ok(())
    }

    /// Loads a file (`file`: its id, `bytes`: its size) from hosts and from
    /// phones that pass it on into this phone's files for passing on.
    /// Answers whether all of it is there.
    ///
    /// # Errors
    /// `offline`: the native part is gone.
    pub async fn load(&self, file: String, bytes: f64, hosts: String) -> Result<bool, JsValue> {
        // Whole numbers up to 2^53 are exact in JavaScript.
        if !(bytes.fract() == 0.0 && (1.0..9_007_199_254_740_992.0).contains(&bytes)) {
            return Err(bad("not a size"));
        }
        let come = self.0.load(id(&file)?, bytes as u64, hops(&hosts)?).await;
        come.map_err(|_| refused(Refused::Offline))
    }
}

fn hops(text: &str) -> Result<Vec<Hop>, JsValue> {
    let list: Vec<MailboxText> = serde_json::from_str(text).map_err(|e| bad(&e.to_string()))?;
    let one = |m: MailboxText| {
        let hop = Hop {
            key: id(&m.key)?,
            relays: m.relays,
            direct: Vec::new(),
        };
        hop.valid().map_err(|e| bad(&e.to_string()))?;
        Ok(hop)
    };
    list.into_iter().map(one).collect()
}

/// Whether a scanned text is the code of a chat room.
#[wasm_bindgen(js_name = isRoomCode)]
#[must_use]
pub fn is_room_code(text: &str) -> bool {
    RoomCode::parse(text).is_some()
}

/// Whether a scanned text is a chat code.
#[wasm_bindgen(js_name = isCode)]
#[must_use]
pub fn is_code(text: &str) -> bool {
    Code::parse(text).is_some()
}
