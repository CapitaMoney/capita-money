// SPDX-License-Identifier: AGPL-3.0-only
//! The doors.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use capita_chat::cert::ChatCert;
use capita_chat::chain::Trusted;
use capita_chat::message::CallStep;
use capita_chat::name::NameCard;
use capita_chat::reach::Hop;
use capita_chat::Denied;
use capita_chat_app::book::Entries;
use capita_chat_app::chat::{Keep, News, Refused, Save, Stands, Status};
use capita_chat_app::code::{hex, key};
use capita_chat_app::{Chat, Code};
use capita_chat_net::check::{system_clock, Checker};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::live::{read_trusted, LiveChain, Source};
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
    posts_per_day: u32,
    mailbox_item_bytes: u32,
    forum_keep_days: u32,
    chain_fresh_secs: u32,
    chain_stale_secs: u32,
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

// ------------------------------------------------------------ the phone

/// One phone's chat.
#[wasm_bindgen]
pub struct ChatPhone {
    chat: Chat<IrohTransport, LiveChain>,
    draft: RefCell<Option<ChatCert>>,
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
                rules.chain_fresh_secs,
                rules.chain_stale_secs,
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
            rules.messages_per_day,
            rules.posts_per_day,
        );
        config.forum_keep_days = rules.forum_keep_days;
        let mut kept = Entries::new();
        for pair in entries.iter() {
            let pair: Array = pair.dyn_into().map_err(|_| bad("entries"))?;
            let k = pair.get(0).as_string().ok_or_else(|| bad("entries"))?;
            kept.insert(unhex(&k)?, Uint8Array::new(&pair.get(1)).to_vec());
        }
        let chat = Chat::open(kept, checker, config, Box::new(JsStore::new(keep)))
            .await
            .map_err(refused)?;
        Ok(Self {
            chat,
            draft: RefCell::new(None),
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
    /// `proofBytes`) and the name card (hex), if there is one.
    ///
    /// # Errors
    /// `me-…`: the account may not write; `later`: the chain cannot be read.
    #[wasm_bindgen(js_name = signIn)]
    pub async fn sign_in(&self, proof: Vec<u8>, name: Option<String>) -> Result<(), JsValue> {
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
        self.chat.sign_in(cert, proof, name).await.map_err(refused)
    }

    /// Goes on the network. `place`: JSON `{ relays, mailbox: { key, relays } }`.
    ///
    /// # Errors
    /// `sign-in`; `offline`.
    #[wasm_bindgen(js_name = goOnline)]
    pub async fn go_online(&self, place: String) -> Result<(), JsValue> {
        let place: Place = serde_json::from_str(&place).map_err(|e| bad(&e.to_string()))?;
        let mailbox = Hop {
            key: id(&place.mailbox.key)?,
            relays: place.mailbox.relays,
            direct: Vec::new(),
        };
        mailbox.valid().map_err(|e| bad(&e.to_string()))?;
        let transport = IrohTransport::bind(IrohConfig {
            secret: self.chat.network_secret().await,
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
            .go_online(transport, hop, mailbox)
            .await
            .map_err(refused)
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
    }

    /// This phone, as JSON: `{ account, name, untilDay, today, code }`.
    ///
    /// # Errors
    /// Never in practice.
    pub async fn myself(&self) -> Result<String, JsValue> {
        let me = self.chat.myself().await.map_err(refused)?;
        Ok(json!({
            "account": me.account.map(|a| hex(&a)),
            "name": me.name,
            "untilDay": me.until_day,
            "today": me.today,
            "code": me.code.map(|c| c.text()),
        })
        .to_string())
    }

    /// Whom the phone knows, as JSON: `[{ chat, account, name, named,
    /// stands: "asked" | "asking" | "open", again }]`.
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
}

/// Whether a scanned text is a chat code.
#[wasm_bindgen(js_name = isCode)]
#[must_use]
pub fn is_code(text: &str) -> bool {
    Code::parse(text).is_some()
}
