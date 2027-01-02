// SPDX-License-Identifier: AGPL-3.0-only
//! The market (ADR 0090): [`capita_market::door`] over iroh, apart from the
//! chat. Its network key is made anew each time and shown to nobody else, so
//! a host cannot tell which member, or which phone of the chat, is looking.

use std::sync::Arc;
use std::time::Duration;

use capita_chat_net::check::system_clock;
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::transport::Transport as _;
use capita_keys::types::Audience;
use capita_market::catalog::{Change, MemoryKeep};
use capita_market::chain::Ledger;
use capita_market::door::{self, Door, Problem};
use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::phone::{bad, call, id, JsChain};

/// How long to wait for a relay.
const RELAY: Duration = Duration::from_secs(8);

fn problem(p: Problem) -> JsValue {
    let e = js_sys::Error::new(&format!("market: {}: {}", p.code, p.about));
    let _ = Reflect::set(&e, &"code".into(), &p.code.into());
    let _ = Reflect::set(&e, &"about".into(), &p.about.into());
    e.into()
}

/// The categories of offers, as JSON.
#[wasm_bindgen(js_name = marketCategories)]
#[must_use]
pub fn categories() -> String {
    door::categories()
}

/// The labels of digital works, as JSON.
#[wasm_bindgen(js_name = marketLabels)]
#[must_use]
pub fn labels() -> String {
    door::labels()
}

/// One phone's market.
#[wasm_bindgen]
pub struct MarketPhone {
    door: Door<IrohTransport, MemoryKeep>,
    transport: IrohTransport,
    kept: Arc<MemoryKeep>,
    keep: Function,
    /// One writes at a time: whoever comes second waits until what the first
    /// one took along is kept too.
    saving: tokio::sync::Mutex<()>,
}

impl MarketPhone {
    /// Hands what changed to the app's store; nothing counts before it is
    /// kept. What could not be kept is handed over again the next time.
    async fn save(&self) -> Result<(), JsValue> {
        let _one = self.saving.lock().await;
        let changes = self.kept.changes();
        let names: Vec<String> = changes.iter().map(|(n, _)| n.clone()).collect();
        let done = self.write(changes).await;
        if done.is_err() {
            self.kept.again(names);
        }
        done
    }

    async fn write(&self, changes: Vec<Change>) -> Result<(), JsValue> {
        let (put, drop) = (Array::new(), Array::new());
        for (name, bytes) in changes {
            match bytes {
                Some(b) => put.push(&Array::of2(
                    &name.into(),
                    &Uint8Array::from(b.as_slice()).into(),
                )),
                None => drop.push(&name.into()),
            };
        }
        if put.length() == 0 && drop.length() == 0 {
            return Ok(());
        }
        let step = Object::new();
        Reflect::set(&step, &"put".into(), &put)?;
        Reflect::set(&step, &"drop".into(), &drop)?;
        if call(&self.keep, &step).await? == JsValue::TRUE {
            Ok(())
        } else {
            Err(problem(Problem {
                code: "not-kept".into(),
                about: String::new(),
            }))
        }
    }

    async fn done<R>(&self, r: Result<R, Problem>) -> Result<R, JsValue> {
        self.save().await?;
        r.map_err(problem)
    }
}

#[wasm_bindgen]
impl MarketPhone {
    /// Opens the market: `audience` (hex) of the chain, `rules` and `hosts`
    /// as JSON, `entries` as `[[name, bytes], …]` from the phone's store,
    /// `read(address)` for the ledger, `keep({ put, drop })` for the store.
    ///
    /// # Errors
    /// Settings that are none; no network.
    pub async fn open(
        audience: String,
        rules: String,
        hosts: String,
        entries: Array,
        read: Function,
        keep: Function,
    ) -> Result<MarketPhone, JsValue> {
        let (rules, fresh, stale) = door::rules(&rules).map_err(problem)?;
        let hosts = door::hosts(&hosts).map_err(problem)?;
        let audience = Audience(id(audience.trim_start_matches("0x"))?);
        let held = entries
            .iter()
            .filter_map(|e| {
                let pair = Array::from(&e);
                Some((
                    pair.get(0).as_string()?,
                    Uint8Array::new(&pair.get(1)).to_vec(),
                ))
            })
            .collect();
        let kept = Arc::new(MemoryKeep::with(held));
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|e| bad(&e.to_string()))?;
        let transport = IrohTransport::bind(IrohConfig {
            secret,
            relays: hosts.iter().flat_map(|h| h.relays.clone()).collect(),
            direct: false,
            publish_direct: false,
            ..IrohConfig::default()
        })
        .await
        .map_err(|e| {
            problem(Problem {
                code: "net".into(),
                about: e.to_string(),
            })
        })?;
        transport.online(RELAY).await;
        let ledger = Ledger::new(Arc::new(JsChain::new(read)), system_clock(), fresh, stale);
        let ledger = Arc::new(ledger);
        Ok(Self {
            door: Door::new(
                transport.clone(),
                hosts,
                kept.clone(),
                rules,
                audience,
                ledger,
            ),
            transport,
            kept,
            keep,
            saving: tokio::sync::Mutex::new(()),
        })
    }

    /// Leaves the network; its key is gone with it.
    pub async fn close(self) {
        self.transport.shutdown().await;
    }

    /// [`Door::sync`]
    pub async fn sync(&self) -> Result<String, JsValue> {
        let done = self.door.sync().await;
        self.done(Ok(done)).await
    }

    /// [`Door::find`]
    pub fn find(&self, query: &str) -> Result<String, JsValue> {
        self.door.find(query).map_err(problem)
    }

    /// [`Door::photo`]
    pub async fn photo(&self, hash: String) -> Result<Vec<u8>, JsValue> {
        self.door.photo(&hash).await.map_err(problem)
    }

    /// [`Door::sample`]
    pub async fn sample(&self, seller: String, hash: String) -> Result<Vec<u8>, JsValue> {
        self.door.sample(&seller, &hash).await.map_err(problem)
    }

    /// [`Door::live_in`]
    #[wasm_bindgen(js_name = liveIn)]
    pub fn live_in(&self, country: &str) -> Result<(), JsValue> {
        self.door.live_in(country).map_err(problem)
    }

    /// [`Door::look_over`]
    #[wasm_bindgen(js_name = lookOver)]
    pub fn look_over(&self, offer: &str) -> Result<Option<String>, JsValue> {
        self.door.look_over(offer).map_err(problem)
    }

    /// [`Door::own`]
    pub fn own(&self, me: &str) -> Result<String, JsValue> {
        self.door.own(me).map_err(problem)
    }

    /// [`Door::until`]
    pub fn until(&self, me: &str) -> Result<Option<u32>, JsValue> {
        self.door.until(me).map_err(problem)
    }

    /// [`Door::draft`]
    pub async fn draft(
        &self,
        me: String,
        signer: Vec<u8>,
        change: String,
    ) -> Result<Vec<u8>, JsValue> {
        let challenge = self.door.draft(&me, &signer, &change).await;
        Ok(self.done(challenge).await?.to_vec())
    }

    /// [`Door::publish`]; `photos`: an array of bytes.
    pub async fn publish(&self, proof: Vec<u8>, photos: Array) -> Result<String, JsValue> {
        let photos: Vec<Vec<u8>> = photos
            .iter()
            .map(|p| Uint8Array::new(&p).to_vec())
            .collect();
        let done = self.door.publish(&proof, &photos).await;
        self.done(done).await
    }

    /// [`Door::push`]
    pub async fn push(&self, me: String) -> Result<String, JsValue> {
        self.door.push(&me).await.map_err(problem)
    }

    /// [`Door::cost`]
    pub fn cost(
        &self,
        seller: &str,
        hash: &str,
        way: &str,
        country: Option<String>,
        ticket: Option<String>,
    ) -> Result<f64, JsValue> {
        let cents = self
            .door
            .cost(seller, hash, way, country.as_deref(), ticket.as_deref());
        // Below 2^53: `offer::MAX_PRICE`.
        #[allow(clippy::cast_precision_loss)]
        let cents = cents.map_err(problem)? as f64;
        Ok(cents)
    }

    /// [`Door::order`]. Kept in the phone's store when it answers.
    pub async fn order(&self, order: String) -> Result<String, JsValue> {
        let done = self.door.order(&order).await;
        self.done(done).await
    }

    /// [`Door::try_order`]
    #[wasm_bindgen(js_name = tryOrder)]
    pub async fn try_order(&self, order: String) -> Result<f64, JsValue> {
        let cents = self.door.try_order(&order).await.map_err(problem)?;
        // Below 2^53: `offer::MAX_PRICE`.
        #[allow(clippy::cast_precision_loss)]
        let cents = cents as f64;
        Ok(cents)
    }

    /// [`Door::bought`]
    #[must_use]
    pub fn bought(&self) -> String {
        self.door.bought()
    }

    /// [`Door::stands`]
    pub async fn stands(&self, order: String) -> Result<String, JsValue> {
        self.door.stands(&order).await.map_err(problem)
    }

    /// [`Door::bring`]
    pub fn bring(&self, me: &str, signer: &[u8], name: &str) -> Result<Vec<u8>, JsValue> {
        let challenge = self.door.bring(me, signer, name).map_err(problem)?;
        Ok(challenge.to_vec())
    }

    /// [`Door::brought`]
    pub fn brought(&self, proof: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.door.brought(proof).map_err(problem)
    }

    /// [`Door::give_bag`]
    #[wasm_bindgen(js_name = giveBag)]
    pub async fn give_bag(
        &self,
        me: String,
        signer: Vec<u8>,
        name: String,
        asked: Vec<u8>,
        orders: String,
        beside: String,
    ) -> Result<String, JsValue> {
        let door = &self.door;
        let bag = door.give_bag(&me, &signer, &name, &asked, &orders, &beside);
        bag.await.map_err(problem)
    }

    /// [`Door::given`]
    pub fn given(&self, proof: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.door.given(proof).map_err(problem)
    }

    /// [`Door::take_bag`]. Kept in the phone's store when it answers.
    #[wasm_bindgen(js_name = takeBag)]
    pub async fn take_bag(&self, me: String, bag: Vec<u8>) -> Result<String, JsValue> {
        let done = self.door.take_bag(&me, &bag).await;
        self.done(done).await
    }

    /// [`Door::ask_again`]
    #[wasm_bindgen(js_name = askAgain)]
    pub fn ask_again(&self, me: &str, signer: &[u8]) -> Result<Vec<u8>, JsValue> {
        let challenge = self.door.ask_again(me, signer).map_err(problem)?;
        Ok(challenge.to_vec())
    }

    /// [`Door::asked_again`]
    #[wasm_bindgen(js_name = askedAgain)]
    pub async fn asked_again(&self, me: String, proof: Vec<u8>) -> Result<(), JsValue> {
        let done = self.door.asked_again(&me, &proof).await;
        self.done(done).await
    }

    /// [`Door::put_again`]
    #[wasm_bindgen(js_name = putAgain)]
    pub async fn put_again(
        &self,
        me: String,
        seller: String,
        order: String,
    ) -> Result<String, JsValue> {
        let done = self.door.put_again(&me, &seller, &order).await;
        done.map_err(problem)
    }

    /// [`Door::take_again`]
    #[wasm_bindgen(js_name = takeAgain)]
    pub async fn take_again(
        &self,
        me: String,
        seller: String,
        order: String,
    ) -> Result<String, JsValue> {
        let done = self.door.take_again(&me, &seller, &order).await;
        self.done(done).await
    }

    /// [`Door::answer_again`]
    #[wasm_bindgen(js_name = answerAgain)]
    pub async fn answer_again(&self, me: String) -> Result<String, JsValue> {
        let done = self.door.answer_again(&me).await;
        self.done(done).await
    }

    /// [`Door::deliver`]
    pub async fn deliver(&self, order: String) -> Result<String, JsValue> {
        self.door.deliver(&order).await.map_err(problem)
    }

    /// [`Door::forget`]
    pub async fn forget(&self, order: String) -> Result<(), JsValue> {
        let done = self.door.forget(&order);
        self.done(done).await
    }

    /// [`Door::answers`]
    pub async fn answers(&self, order: String) -> Result<String, JsValue> {
        self.door.answers(&order).await.map_err(problem)
    }

    /// [`Door::ordered`]
    pub async fn ordered(&self, me: String, order: String) -> Result<String, JsValue> {
        let done = self.door.ordered(&me, &order).await;
        self.done(done).await
    }

    /// [`Door::lock`]. The key is in the phone's store when it answers.
    pub async fn lock(
        &self,
        item: String,
        work: Vec<u8>,
        sample: Option<Vec<u8>>,
    ) -> Result<String, JsValue> {
        let done = self.door.lock(&item, &work, sample.as_deref());
        self.done(done).await
    }

    /// [`Door::give`]
    pub async fn give(
        &self,
        item: String,
        work: Vec<u8>,
        sample: Option<Vec<u8>>,
    ) -> Result<String, JsValue> {
        let done = self.door.give(&item, &work, sample.as_deref()).await;
        self.done(done).await
    }

    /// [`Door::give_rings`]
    #[wasm_bindgen(js_name = giveRings)]
    pub async fn give_rings(&self, me: String) -> Result<String, JsValue> {
        self.door.give_rings(&me).await.map_err(problem)
    }

    /// [`Door::own_file`]
    #[wasm_bindgen(js_name = ownFile)]
    pub async fn own_file(&self, item: String) -> Result<Vec<u8>, JsValue> {
        self.door.own_file(&item).await.map_err(problem)
    }

    /// [`Door::take_keys`]. The keys are in the phone's store when it answers.
    #[wasm_bindgen(js_name = takeKeys)]
    pub async fn take_keys(&self, order: String) -> Result<String, JsValue> {
        let done = self.door.take_keys(&order).await;
        self.done(done).await
    }

    /// [`Door::keys_of`]
    #[wasm_bindgen(js_name = keysOf)]
    pub fn keys_of(&self, order: &str) -> Result<String, JsValue> {
        self.door.keys_of(order).map_err(problem)
    }

    /// [`Door::open_bought`]
    #[wasm_bindgen(js_name = openBought)]
    pub async fn open_bought(&self, order: String, item: String) -> Result<Vec<u8>, JsValue> {
        let done = self.door.open_bought(&order, &item).await;
        // Without room for its key the work opens all the same; the next
        // change tries once more.
        let _ = self.save().await;
        done.map_err(problem)
    }

    /// [`Door::on_its_way`]
    #[wasm_bindgen(js_name = onItsWay)]
    pub fn on_its_way(&self, order: &str, item: &str) -> Result<String, JsValue> {
        self.door.on_its_way(order, item).map_err(problem)
    }
    /// [`Door::listening`]. The ring is in the phone's store when it answers.
    pub async fn listening(&self, order: String) -> Result<String, JsValue> {
        let done = self.door.listening(&order).await;
        self.done(done).await
    }

    /// [`Door::hear`]
    pub async fn hear(
        &self,
        order: String,
        item: String,
        from: u32,
        count: u32,
    ) -> Result<Vec<u8>, JsValue> {
        let done = self.door.hear(&order, &item, from, count).await;
        self.done(done).await
    }

    /// [`Door::has_keys`]
    #[wasm_bindgen(js_name = hasKeys)]
    pub fn has_keys(&self, me: &str, item: &str) -> Result<bool, JsValue> {
        self.door.has_keys(me, item).map_err(problem)
    }

    /// [`Door::can_send`]
    #[wasm_bindgen(js_name = canSend)]
    pub async fn can_send(&self, me: String, order: String) -> Result<bool, JsValue> {
        self.door.can_send(&me, &order).await.map_err(problem)
    }

    /// [`Door::send_key`]
    #[wasm_bindgen(js_name = sendKey)]
    pub async fn send_key(&self, me: String, order: String) -> Result<String, JsValue> {
        let done = self.door.send_key(&me, &order).await;
        self.done(done).await
    }

    /// [`Door::answer`]
    pub async fn answer(
        &self,
        me: String,
        order: String,
        kind: String,
        text: String,
    ) -> Result<String, JsValue> {
        let done = self.door.answer(&me, &order, &kind, &text).await;
        self.done(done).await
    }

    /// [`Door::hearing_desk`]. Its secret is in the phone's store when it
    /// answers.
    #[wasm_bindgen(js_name = hearingDesk)]
    pub async fn hearing_desk(&self, me: String) -> Result<String, JsValue> {
        let done = self.door.hearing_desk(&me).await;
        self.done(done).await
    }

    /// [`Door::write_words`]. In the phone's store when it answers.
    #[wasm_bindgen(js_name = writeWords)]
    pub async fn write_words(&self, me: String, words: String) -> Result<String, JsValue> {
        let done = self.door.write_words(&me, &words).await;
        self.done(done).await
    }

    /// [`Door::hearing`]
    pub async fn hearing(&self, me: String, subject: String) -> Result<String, JsValue> {
        let done = self.door.hearing(&me, &subject).await;
        self.done(done).await
    }

    /// [`Door::write_report`]
    #[wasm_bindgen(js_name = writeReport)]
    pub async fn write_report(
        &self,
        me: String,
        text: String,
        signer: String,
    ) -> Result<String, JsValue> {
        let done = self.door.write_report(&me, &text, &signer);
        self.done(done).await
    }

    /// [`Door::tell_report`]
    #[wasm_bindgen(js_name = tellReport)]
    pub async fn tell_report(&self, draft: String, proof: String) -> Result<String, JsValue> {
        let done = self.door.tell_report(&draft, &proof).await;
        self.done(done).await
    }

    /// [`Door::reports`]
    pub async fn reports(&self, me: String) -> Result<String, JsValue> {
        let done = self.door.reports(&me).await;
        self.done(done).await
    }

    /// [`Door::hearings`]
    pub async fn hearings(&self) -> Result<String, JsValue> {
        let all = self.door.hearings();
        self.done(Ok(all)).await
    }
}
