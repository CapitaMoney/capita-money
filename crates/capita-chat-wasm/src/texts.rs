// SPDX-License-Identifier: AGPL-3.0-only
//! Signed texts from peers (ADR 0055): a reader of its own, apart from the
//! chat. Its network key is made for this one use and shown to nobody else,
//! so a peer cannot tell which member, or which phone of the chat, reads.

use std::time::Duration;

use capita_chat::reach::Hop;
use capita_chat_net::content::{ContentRules, PageRef, Reading};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::transport::Transport as _;
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use crate::phone::{bad, id, refused};

/// How long to wait for a relay.
const RELAY: Duration = Duration::from_secs(8);

/// The app's `core/content.js` `RULES`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rules {
    publishers: Vec<String>,
    needed: u32,
    blocked: Vec<String>,
    page_bytes: usize,
}

#[derive(Deserialize)]
struct Peer {
    key: String,
    relays: Vec<String>,
}

/// Reads texts from peers. The app checks again what it gets
/// (`core/content.js`).
#[wasm_bindgen]
pub struct TextReader {
    transport: IrohTransport,
    rules: ContentRules,
    peer: Hop,
}

#[wasm_bindgen]
impl TextReader {
    /// Goes on the network with a fresh key. `rules`: `core/content.js`
    /// `RULES` as JSON; `peer`: JSON `{ key, relays }` of a host that keeps
    /// texts.
    ///
    /// # Errors
    /// Settings that are none; no network.
    pub async fn open(rules: String, peer: String) -> Result<TextReader, JsValue> {
        let rules: Rules = serde_json::from_str(&rules).map_err(|e| bad(&e.to_string()))?;
        let peer: Peer = serde_json::from_str(&peer).map_err(|e| bad(&e.to_string()))?;
        let ids = |list: &[String]| list.iter().map(|x| id(x)).collect::<Result<Vec<_>, _>>();
        let rules = ContentRules {
            publishers: ids(&rules.publishers)?,
            needed: rules.needed,
            blocked: ids(&rules.blocked)?.into_iter().collect(),
            page_bytes: rules.page_bytes,
        };
        let peer = Hop {
            key: id(&peer.key)?,
            relays: peer.relays,
            direct: Vec::new(),
        };
        peer.valid().map_err(|e| bad(&e.to_string()))?;
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|e| bad(&e.to_string()))?;
        let transport = IrohTransport::bind(IrohConfig {
            secret,
            relays: peer.relays.clone(),
            direct: false,
            publish_direct: false,
            ..IrohConfig::default()
        })
        .await
        .map_err(|e| refused(e.into()))?;
        transport.online(RELAY).await;
        Ok(Self {
            transport,
            rules,
            peer,
        })
    }

    /// The peer's package of a book, as text; nothing if it has none.
    ///
    /// # Errors
    /// The peer is not there, keeps no texts, or sent what does not hold.
    pub async fn book(&self, book: String, lang: String) -> Result<Option<String>, JsValue> {
        let from = self.reading().await?;
        let package = from.package(&book, &lang, &self.rules).await;
        Ok(package.map_err(|e| refused(e.into()))?.map(|p| p.text))
    }

    /// The page with this hash (hex) and size; nothing if the peer has it
    /// not.
    ///
    /// # Errors
    /// The peer is not there, keeps no texts, or sent other bytes.
    pub async fn page(&self, sha256: String, bytes: usize) -> Result<Option<Vec<u8>>, JsValue> {
        let page = PageRef {
            id: String::new(),
            title: String::new(),
            sha256: id(&sha256)?,
            bytes,
        };
        let from = self.reading().await?;
        let got = from.page(&page, &self.rules).await;
        got.map_err(|e| refused(e.into()))
    }

    /// Leaves the network; the key is gone with it.
    pub async fn close(self) {
        self.transport.shutdown().await;
    }

    async fn reading(
        &self,
    ) -> Result<Reading<<IrohTransport as capita_chat_net::Transport>::Conn>, JsValue> {
        Reading::from(&self.transport, &self.peer)
            .await
            .map_err(|e| refused(e.into()))
    }
}
