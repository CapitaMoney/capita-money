// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Certificates and signatures the wallet's and the card's answers rest on.

use std::path::Path;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use openssl::bn::{BigNum, BigNumContext};
use openssl::ec::{EcGroup, EcKey, EcPointRef};
use openssl::ecdsa::EcdsaSig;
use openssl::nid::Nid;
use openssl::pkey::{HasPublic, PKeyRef, Private, Public};
use openssl::stack::Stack;
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::{X509VerifyFlags, X509VerifyParam};
use openssl::x509::{X509StoreContext, X509};
use serde_json::{json, Value};

/// Most certificates in one chain.
const MOST_CHAIN: usize = 5;

/// Text in base64url without padding.
#[must_use]
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Bytes of base64url without padding.
#[must_use]
pub fn unb64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

/// The certificates a state's issuers of personal data hang on.
pub struct Anchors(Vec<X509>);

impl Anchors {
    /// Every certificate in the files of a folder (PEM or DER).
    ///
    /// # Errors
    /// A file that is no certificate, or an empty folder.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let problem = |e: std::io::Error| format!("{}: {e}", folder.display());
        let mut all = Vec::new();
        for entry in std::fs::read_dir(folder).map_err(problem)? {
            let path = entry.map_err(problem)?.path();
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let read = X509::stack_from_pem(&bytes)
                .ok()
                .filter(|c| !c.is_empty())
                .or_else(|| X509::from_der(&bytes).ok().map(|c| vec![c]))
                .ok_or_else(|| format!("{}: no certificate", path.display()))?;
            all.extend(read);
        }
        Self::new(all).ok_or_else(|| format!("{}: no certificates", folder.display()))
    }

    /// These certificates; `None` for none.
    #[must_use]
    pub fn new(all: Vec<X509>) -> Option<Self> {
        (!all.is_empty()).then_some(Self(all))
    }

    /// How many.
    #[must_use]
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// The certificate that signed, if its `chain` (DER, that one first)
    /// ends at one of these and every link is valid at `now`.
    #[must_use]
    pub fn signer(&self, chain: &[Vec<u8>], now: u64) -> Option<X509> {
        if chain.len() > MOST_CHAIN {
            return None;
        }
        let mut chain = chain
            .iter()
            .map(|der| X509::from_der(der).ok())
            .collect::<Option<Vec<_>>>()?
            .into_iter();
        let leaf = chain.next()?;
        let mut store = X509StoreBuilder::new().ok()?;
        for anchor in &self.0 {
            store.add_cert(anchor.clone()).ok()?;
        }
        let mut param = X509VerifyParam::new().ok()?;
        param.set_time(i64::try_from(now).ok()?);
        // An anchor need not be self-signed: the lists name what they name.
        param.set_flags(X509VerifyFlags::PARTIAL_CHAIN).ok()?;
        store.set_param(&param).ok()?;
        let store = store.build();
        let mut between = Stack::new().ok()?;
        for cert in chain {
            between.push(cert).ok()?;
        }
        let good = X509StoreContext::new()
            .ok()?
            .init(&store, &leaf, &between, |context| context.verify_cert())
            .ok()?;
        good.then_some(leaf)
    }
}

/// The curve everything here is on.
///
/// # Errors
/// `OpenSSL` does not know it.
pub fn p256() -> Result<EcGroup, openssl::error::ErrorStack> {
    EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)
}

/// ES256: ECDSA on P-256 with SHA-256, the signature as r ‖ s.
#[must_use]
pub fn es256<T: HasPublic>(key: &PKeyRef<T>, message: &[u8], signature: &[u8]) -> bool {
    let check = || -> Option<bool> {
        let key = key.ec_key().ok()?;
        if key.group().curve_name() != Some(Nid::X9_62_PRIME256V1) || signature.len() != 64 {
            return None;
        }
        let (r, s) = signature.split_at_checked(32)?;
        let signature = EcdsaSig::from_private_components(
            BigNum::from_slice(r).ok()?,
            BigNum::from_slice(s).ok()?,
        )
        .ok()?;
        signature.verify(&openssl::sha::sha256(message), &key).ok()
    };
    check().unwrap_or(false)
}

/// Signs with ES256.
///
/// # Errors
/// The key is of another kind.
pub fn sign_es256(key: &EcKey<Private>, message: &[u8]) -> Result<Vec<u8>, String> {
    let sign = || -> Result<Vec<u8>, openssl::error::ErrorStack> {
        let signature = EcdsaSig::sign(&openssl::sha::sha256(message), key)?;
        let mut out = signature.r().to_vec_padded(32)?;
        out.extend(signature.s().to_vec_padded(32)?);
        Ok(out)
    };
    sign().map_err(|e| e.to_string())
}

/// The two coordinates of a point.
///
/// # Errors
/// It is not on the curve.
pub fn coordinates(point: &EcPointRef) -> Result<(Vec<u8>, Vec<u8>), openssl::error::ErrorStack> {
    let (mut x, mut y, mut context) = (BigNum::new()?, BigNum::new()?, BigNumContext::new()?);
    point.affine_coordinates(p256()?.as_ref(), &mut x, &mut y, &mut context)?;
    Ok((x.to_vec_padded(32)?, y.to_vec_padded(32)?))
}

/// A public key from its coordinates; `None` if they are not on the curve.
#[must_use]
pub fn point(x: &[u8], y: &[u8]) -> Option<EcKey<Public>> {
    if x.len() != 32 || y.len() != 32 {
        return None;
    }
    EcKey::from_public_key_affine_coordinates(
        p256().ok()?.as_ref(),
        BigNum::from_slice(x).ok()?.as_ref(),
        BigNum::from_slice(y).ok()?.as_ref(),
    )
    .ok()
}

/// A public key in JSON (RFC 7517), of the kind `EC`/`P-256`.
#[must_use]
pub fn from_jwk(jwk: &Value) -> Option<EcKey<Public>> {
    let text = |name: &str| jwk.get(name).and_then(Value::as_str);
    if text("kty") != Some("EC") || text("crv") != Some("P-256") {
        return None;
    }
    point(&unb64(text("x")?)?, &unb64(text("y")?)?)
}

/// The same the other way.
///
/// # Errors
/// The key is on another curve.
pub fn to_jwk<T: HasPublic>(
    key: &openssl::ec::EcKeyRef<T>,
) -> Result<Value, openssl::error::ErrorStack> {
    let (x, y) = coordinates(key.public_key())?;
    Ok(json!({ "kty": "EC", "crv": "P-256", "x": b64(&x), "y": b64(&y) }))
}

/// The name a key has by its content (RFC 7638): SHA-256 of its members in
/// their order.
#[must_use]
pub fn thumbprint(jwk: &Value) -> Option<[u8; 32]> {
    let text = |name: &str| jwk.get(name).and_then(Value::as_str);
    let canonical = format!(
        r#"{{"crv":"{}","kty":"{}","x":"{}","y":"{}"}}"#,
        text("crv")?,
        text("kty")?,
        text("x")?,
        text("y")?
    );
    Some(openssl::sha::sha256(canonical.as_bytes()))
}

/// A signed JSON text (JWS, compact form), read but not checked.
pub struct Jws {
    /// Its head.
    pub header: Value,
    /// What it says.
    pub payload: Value,
    signed: String,
    signature: Vec<u8>,
}

impl Jws {
    /// Reads one.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let (signed, signature) = text.rsplit_once('.')?;
        let (header, payload) = signed.split_once('.')?;
        Some(Self {
            header: serde_json::from_slice(&unb64(header)?).ok()?,
            payload: serde_json::from_slice(&unb64(payload)?).ok()?,
            signed: signed.to_owned(),
            signature: unb64(signature)?,
        })
    }

    /// Whether it is of the kind `typ`, says ES256 and is signed by `key`.
    /// Heads that ask for something this program does not know count for
    /// nothing.
    #[must_use]
    pub fn by<T: HasPublic>(&self, key: &PKeyRef<T>, typ: &str) -> bool {
        let text = |name: &str| self.header.get(name).and_then(Value::as_str);
        text("alg") == Some("ES256")
            && text("typ").is_some_and(|t| t.trim_start_matches("application/") == typ)
            && self.header.get("crit").is_none()
            && es256(key, self.signed.as_bytes(), &self.signature)
    }

    /// The certificates in its head (`x5c`), the signer's first.
    #[must_use]
    pub fn chain(&self) -> Option<Vec<Vec<u8>>> {
        self.header
            .get("x5c")?
            .as_array()?
            .iter()
            .map(|c| STANDARD.decode(c.as_str()?).ok())
            .collect()
    }

    /// What it says, if its signer hangs on one of `anchors`.
    #[must_use]
    pub fn trusted(self, typ: &str, anchors: &Anchors, now: u64) -> Option<Value> {
        let signer = anchors.signer(&self.chain()?, now)?;
        self.by(signer.public_key().ok()?.as_ref(), typ)
            .then_some(self.payload)
    }
}

/// Signs `payload` as a JWS with the given head.
///
/// # Errors
/// The key is of another kind.
pub fn jws(key: &EcKey<Private>, header: &Value, payload: &Value) -> Result<String, String> {
    let signed = format!(
        "{}.{}",
        b64(header.to_string().as_bytes()),
        b64(payload.to_string().as_bytes())
    );
    let signature = sign_es256(key, signed.as_bytes())?;
    Ok(format!("{signed}.{}", b64(&signature)))
}
