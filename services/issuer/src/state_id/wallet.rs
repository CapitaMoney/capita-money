// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The question to an EU wallet and its answer: `OpenID4VP` 1.0 in the shape
//! of the high assurance profile (HAIP 1.0).
//!
//! 1. The phone opens [`Asker::link`]; the wallet fetches the question
//!    ([`Asker::question`]), signed by this service: which three statements,
//!    a random number, and a key for the answer made for this one question.
//! 2. The person agrees in the wallet; it sends the answer, encrypted for
//!    that key ([`Question::open`]).
//! 3. [`person`] checks what is in it.

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use openssl::derive::Deriver;
use openssl::ec::EcKey;
use openssl::pkey::{PKey, Private};
use openssl::symm::{decrypt_aead, Cipher};
use openssl::x509::X509;
use serde::Deserialize;
use serde_json::{json, Value};

use super::keys::{b64, from_jwk, jws, p256, thumbprint, to_jwk, unb64, Anchors};
use super::status::{over_https, stands, Fetch};
use super::{mdoc, sd_jwt, Asked, Claims, Unfit, DOCTYPE, VCT};

/// Names of the two ways the same data may come in.
const AS_TEXT: &str = "pid-text";
const AS_BINARY: &str = "pid-binary";

/// `[checks.wallet]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletConfig {
    /// This service as phones reach it: `https://…`, no slash at the end.
    pub url: String,
    /// Where the person goes back to: the address of the app.
    pub app: String,
    /// The certificate wallets know this service by (PEM, its own first,
    /// without the root).
    pub certificate_file: PathBuf,
    /// Its key (PEM, P-256).
    pub key_file: PathBuf,
    /// Folder with the certificates of the states' issuers.
    pub trust: PathBuf,
    /// Purposes (extended key usage) an issuer's certificate may name.
    #[serde(default)]
    pub person_purposes: Vec<String>,
    /// The same for whoever signs lists of revoked credentials.
    #[serde(default)]
    pub list_purposes: Vec<String>,
}

/// This service towards wallets.
pub struct Asker {
    url: String,
    chain: Vec<Vec<u8>>,
    key: EcKey<Private>,
    client: String,
    anchors: Anchors,
    fetch: Fetch,
}

/// One question, until it is answered.
pub struct Question {
    /// Random number the answer is bound to.
    nonce: String,
    /// Key the answer is encrypted for.
    key: EcKey<Private>,
    /// The public half, with name and use.
    jwk: Value,
    thumbprint: [u8; 32],
}

impl Asker {
    /// Reads certificate, key and the issuers' certificates.
    ///
    /// # Errors
    /// Which of them is missing or does not fit.
    pub fn load(config: &WalletConfig) -> Result<Self, String> {
        let read =
            |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
        let chain = X509::stack_from_pem(&read(&config.certificate_file)?)
            .map_err(|e| format!("{}: {e}", config.certificate_file.display()))?;
        let key = PKey::private_key_from_pem(&read(&config.key_file)?)
            .map_err(|e| format!("{}: {e}", config.key_file.display()))?;
        Self::new(
            &config.url,
            &chain,
            &key,
            Anchors::load(&config.trust)?
                .for_purposes(&config.person_purposes, &config.list_purposes),
            over_https(),
        )
    }

    /// From its parts.
    ///
    /// # Errors
    /// Key and certificate do not belong together.
    pub fn new(
        url: &str,
        chain: &[X509],
        key: &PKey<Private>,
        anchors: Anchors,
        fetch: Fetch,
    ) -> Result<Self, String> {
        let own = chain.first().ok_or("[checks.wallet] no certificate")?;
        let fits = own.public_key().is_ok_and(|p| p.public_eq(key));
        let key = key
            .ec_key()
            .map_err(|_| "[checks.wallet] key_file: not a key on P-256")?;
        if !fits || to_jwk(&key).is_err() {
            return Err("[checks.wallet] certificate and key do not belong together".into());
        }
        let chain = chain
            .iter()
            .map(|c| c.to_der())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        // The name wallets see: the hash of the certificate.
        let hash = chain.first().map(|der| openssl::sha::sha256(der));
        Ok(Self {
            url: url.trim_end_matches('/').to_owned(),
            client: format!("x509_hash:{}", b64(&hash.unwrap_or_default())),
            chain,
            key,
            anchors,
            fetch,
        })
    }

    /// How many issuers' certificates are known.
    #[must_use]
    pub fn issuers(&self) -> usize {
        self.anchors.count()
    }

    /// The address that opens the wallet for the question `id`.
    #[must_use]
    pub fn link(&self, id: &str) -> String {
        format!(
            "openid4vp://?client_id={}&request_uri={}&request_uri_method=post",
            crate::checks::escape(&self.client),
            crate::checks::escape(&format!("{}/v1/wallet/question/{id}", self.url)),
        )
    }

    fn answer_to(&self, id: &str) -> String {
        format!("{}/v1/wallet/answer/{id}", self.url)
    }

    /// The question `id` as the wallet reads it. `wallet_nonce`: a random
    /// number of the wallet's, given back.
    ///
    /// # Errors
    /// This service cannot sign.
    pub fn question(
        &self,
        id: &str,
        question: &Question,
        wallet_nonce: Option<&str>,
    ) -> Result<String, String> {
        let names = ["family_name", "given_name"];
        let text: Vec<Value> = names
            .iter()
            .chain(&["birthdate"])
            .map(|n| json!({ "path": [n] }))
            .collect();
        let binary: Vec<Value> = names
            .iter()
            .chain(&["birth_date"])
            .map(|n| json!({ "path": [DOCTYPE, n], "intent_to_retain": false }))
            .collect();
        let mut payload = json!({
            "aud": "https://self-issued.me/v2",
            "client_id": self.client,
            "response_type": "vp_token",
            "response_mode": "direct_post.jwt",
            "response_uri": self.answer_to(id),
            "nonce": question.nonce,
            "state": id,
            "dcql_query": {
                "credentials": [
                    { "id": AS_TEXT, "format": "dc+sd-jwt", "meta": { "vct_values": [VCT] }, "claims": text },
                    { "id": AS_BINARY, "format": "mso_mdoc", "meta": { "doctype_value": DOCTYPE }, "claims": binary },
                ],
                "credential_sets": [{ "options": [[AS_TEXT], [AS_BINARY]] }],
            },
            "client_metadata": {
                "jwks": { "keys": [question.jwk] },
                "encrypted_response_enc_values_supported": ["A256GCM", "A128GCM"],
                "vp_formats_supported": {
                    "dc+sd-jwt": { "sd-jwt_alg_values": ["ES256"], "kb-jwt_alg_values": ["ES256"] },
                    "mso_mdoc": { "issuerauth_alg_values": [-7, -9], "deviceauth_alg_values": [-7, -9] },
                },
            },
        });
        if let (Some(nonce), Some(fields)) = (wallet_nonce, payload.as_object_mut()) {
            fields.insert("wallet_nonce".into(), json!(nonce));
        }
        let x5c: Vec<String> = self.chain.iter().map(|der| STANDARD.encode(der)).collect();
        let header = json!({ "alg": "ES256", "typ": "oauth-authz-req+jwt", "x5c": x5c });
        jws(&self.key, &header, &payload)
    }

    /// Whom the opened answer is about; whether it was taken back is asked
    /// apart ([`Self::stands`]).
    ///
    /// # Errors
    /// Why it does not count.
    pub fn person(
        &self,
        id: &str,
        question: &Question,
        answer: &Value,
        now: u64,
    ) -> Result<Claims, Unfit> {
        if answer.get("state").and_then(Value::as_str) != Some(id) {
            return Err(Unfit::Binding);
        }
        let shown = answer
            .get("vp_token")
            .and_then(Value::as_object)
            .ok_or(Unfit::Broken("nothing shown"))?;
        let mut all = shown.iter();
        let (Some((name, list)), None) = (all.next(), all.next()) else {
            return Err(Unfit::Broken("not one credential"));
        };
        let one = match list.as_array().map(Vec::as_slice) {
            Some([one]) => one.as_str(),
            _ => None,
        }
        .ok_or(Unfit::Broken("not one credential"))?;
        let answer_to = self.answer_to(id);
        let asked = Asked {
            client: &self.client,
            nonce: &question.nonce,
            thumbprint: &question.thumbprint,
            answer_to: &answer_to,
            now,
        };
        match name.as_str() {
            AS_TEXT => sd_jwt::check(one, &asked, &self.anchors),
            AS_BINARY => {
                let bytes = unb64(one).ok_or(Unfit::Broken("binary data"))?;
                mdoc::check(&bytes, &asked, &self.anchors)
            }
            _ => Err(Unfit::Broken("another credential than asked for")),
        }
    }

    /// Whether the state has not taken it back.
    ///
    /// # Errors
    /// [`Unfit::Revoked`]; [`Unfit::Later`] if that cannot be told now.
    pub fn stands(&self, claims: &Claims, now: u64) -> Result<(), Unfit> {
        stands(claims, &self.fetch, &self.anchors, now)
    }
}

impl Question {
    /// A new one.
    ///
    /// # Errors
    /// No random numbers.
    pub fn new() -> Result<Self, String> {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let make = || -> Result<_, openssl::error::ErrorStack> {
            let key = EcKey::generate(p256()?.as_ref())?;
            let jwk = to_jwk(&key)?;
            Ok((key, jwk))
        };
        let (key, mut jwk) = make().map_err(|e| e.to_string())?;
        let thumbprint = thumbprint(&jwk).ok_or("the key has no name")?;
        if let Some(fields) = jwk.as_object_mut() {
            fields.insert("kid".into(), json!(b64(&thumbprint)));
            fields.insert("alg".into(), json!("ECDH-ES"));
            fields.insert("use".into(), json!("enc"));
        }
        Ok(Self {
            nonce: b64(&random),
            key,
            jwk,
            thumbprint,
        })
    }

    /// Opens an answer (JWE, compact form; `ECDH-ES` with AES-GCM).
    #[must_use]
    pub fn open(&self, sealed: &str) -> Option<Value> {
        let parts: Vec<&str> = sealed.trim().split('.').collect();
        let [head, wrapped, iv, text, tag] = parts.as_slice() else {
            return None;
        };
        let header: Value = serde_json::from_slice(&unb64(head)?).ok()?;
        let said = |name: &str| header.get(name).and_then(Value::as_str);
        if said("alg") != Some("ECDH-ES")
            || said("kid") != self.jwk.get("kid").and_then(Value::as_str)
            || header.get("crit").is_some()
            || header.get("zip").is_some()
            || !wrapped.is_empty()
        {
            return None;
        }
        let (cipher, size) = match said("enc")? {
            "A128GCM" => (Cipher::aes_128_gcm(), 16u8),
            "A256GCM" => (Cipher::aes_256_gcm(), 32u8),
            _ => return None,
        };
        let party = |name: &str| match header.get(name) {
            None => Some(Vec::new()),
            Some(text) => unb64(text.as_str()?),
        };
        let theirs = PKey::from_ec_key(from_jwk(header.get("epk")?)?).ok()?;
        let mine = PKey::from_ec_key(self.key.clone()).ok()?;
        let mut deriver = Deriver::new(&mine).ok()?;
        deriver.set_peer(&theirs).ok()?;
        let shared = deriver.derive_to_vec().ok()?;
        let key = agreed(&shared, said("enc")?, &party("apu")?, &party("apv")?, size)?;
        let (iv, tag) = (unb64(iv)?, unb64(tag)?);
        if iv.len() != 12 || tag.len() != 16 {
            return None;
        }
        let plain = decrypt_aead(
            cipher,
            &key,
            Some(&iv),
            head.as_bytes(),
            &unb64(text)?,
            &tag,
        );
        serde_json::from_slice(&plain.ok()?).ok()
    }
}

/// The key both sides reach (RFC 7518, 4.6.2): one round of SHA-256 is
/// enough for both sizes.
#[must_use]
pub fn agreed(shared: &[u8], enc: &str, apu: &[u8], apv: &[u8], size: u8) -> Option<Vec<u8>> {
    let part = |bytes: &[u8]| -> Option<Vec<u8>> {
        let mut out = u32::try_from(bytes.len()).ok()?.to_be_bytes().to_vec();
        out.extend_from_slice(bytes);
        Some(out)
    };
    let mut input = 1u32.to_be_bytes().to_vec();
    input.extend_from_slice(shared);
    input.extend(part(enc.as_bytes())?);
    input.extend(part(apu)?);
    input.extend(part(apv)?);
    input.extend_from_slice(&u32::from(size).checked_mul(8)?.to_be_bytes());
    openssl::sha::sha256(&input)
        .get(..usize::from(size))
        .map(<[u8]>::to_vec)
}
