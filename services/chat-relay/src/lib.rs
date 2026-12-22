// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-chat-relay` – a relay of the verified chat (ADR 0039, rule 43).
//!
//! An iroh relay: devices that cannot reach each other directly (NAT,
//! firewalls, browsers) talk through it; it also helps them find the direct
//! path (hole punching) and tells each its public address (QUIC address
//! discovery). It sees which network keys talk, when and how much – never
//! what: the QUIC connections inside are end-to-end encrypted, the letters
//! a second time by the seal.
//!
//! Any member can run one; devices name theirs in their reach card. This
//! crate is the upstream relay server with a configuration file in the
//! style of the other services: a TLS certificate of its own (the alpha's
//! own CA on the mini server) or Let's Encrypt, rate limits, and optionally
//! a file of the network keys allowed to use it (re-read every minute).
//!
//! ```toml
//! http = "0.0.0.0:3340"
//! public_urls = ["https://relay.example.org:3443"]
//! quic = "0.0.0.0:7842"
//!
//! [tls]
//! https = "0.0.0.0:3443"
//! cert_file = "secrets/relay.crt"
//! key_file = "secrets/relay.key"
//! ```

pub mod stun;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use iroh_base::RelayUrl;
use iroh_relay::server::{
    Access, AccessControl, AcmeConfig, AllowAll, CertConfig, ClientRateLimit, ClientRequest,
    Limits, QuicConfig, RelayConfig, RelayUrls, Server, ServerConfig, TlsConfig,
};
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde::Deserialize;

/// How often the file of allowed keys is read again.
pub const ALLOW_RELOAD: Duration = Duration::from_secs(60);

/// The configuration file.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Plain HTTP: the captive-portal probe; without `[tls]` also the relay
    /// itself (tests, a LAN behind a TLS proxy).
    pub http: SocketAddr,
    /// The URLs devices use for this relay, as in their reach cards; the
    /// relay signs them in its handshake.
    pub public_urls: Vec<String>,
    /// QUIC address discovery (UDP); needs `[tls]`.
    pub quic: Option<SocketAddr>,
    /// Where phones ask for their public address before a video call (STUN
    /// over UDP, [`stun`]). None: calls find no way through home routers.
    pub stun: Option<SocketAddr>,
    /// HTTPS.
    pub tls: Option<Tls>,
    /// Rate limits.
    #[serde(default)]
    pub limits: LimitSettings,
    /// A file of the network keys (64 hex digits, one per line, `#`
    /// comments) allowed to use the relay. None: everybody.
    pub allow_file: Option<PathBuf>,
}

/// HTTPS: a certificate of its own, or Let's Encrypt.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tls {
    /// Where HTTPS listens.
    pub https: SocketAddr,
    /// Certificate chain (PEM).
    pub cert_file: Option<PathBuf>,
    /// Private key (PEM).
    pub key_file: Option<PathBuf>,
    /// Let's Encrypt instead of the files.
    pub acme: Option<Acme>,
}

/// Let's Encrypt.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Acme {
    /// The relay's domain names.
    pub domains: Vec<String>,
    /// Contacts (`mailto:…`).
    #[serde(default)]
    pub contact: Vec<String>,
    /// Where certificates and the account are kept.
    pub cache_dir: PathBuf,
    /// The staging directory (tests of the setup).
    #[serde(default)]
    pub staging: bool,
}

/// Rate limits (all optional).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LimitSettings {
    /// Bytes per second one client may send through the relay.
    pub bytes_per_second: Option<u32>,
    /// Burst on top of that.
    pub burst_bytes: Option<u32>,
    /// New connections per second the relay accepts.
    pub accept_per_second: Option<f64>,
    /// Burst on top of that.
    pub accept_burst: Option<usize>,
}

impl Settings {
    /// Reads a configuration file; relative paths in it are taken from the
    /// file's directory.
    ///
    /// # Errors
    /// Not readable; not valid.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut s: Self = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        if let Some(t) = &mut s.tls {
            t.cert_file.as_mut().map(fix);
            t.key_file.as_mut().map(fix);
            if let Some(a) = &mut t.acme {
                fix(&mut a.cache_dir);
            }
        }
        s.allow_file.as_mut().map(fix);
        s.check()?;
        Ok(s)
    }

    /// Checks what the server would only find out later.
    ///
    /// # Errors
    /// What is wrong.
    pub fn check(&self) -> Result<(), String> {
        if self.public_urls.is_empty() {
            return Err("public_urls: at least one".into());
        }
        self.relay_urls()?;
        if self.quic.is_some() && self.tls.is_none() {
            return Err("quic needs [tls]".into());
        }
        if let Some(t) = &self.tls {
            match (&t.cert_file, &t.key_file, &t.acme) {
                (Some(_), Some(_), None) | (None, None, Some(_)) => {}
                _ => return Err("[tls]: either cert_file and key_file, or [tls.acme]".into()),
            }
        }
        Ok(())
    }

    fn relay_urls(&self) -> Result<RelayUrls, String> {
        let urls = self
            .public_urls
            .iter()
            .map(|u| {
                u.parse::<RelayUrl>()
                    .map_err(|e| format!("public_urls: {u}: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        RelayUrls::new(urls).map_err(|e| format!("public_urls: {e}"))
    }
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// A TLS server configuration from PEM files.
///
/// # Errors
/// Not readable; no certificate; no key; they do not fit.
pub fn tls_from_files(cert: &Path, key: &Path) -> Result<rustls::ServerConfig, String> {
    let certs = CertificateDer::pem_file_iter(cert)
        .map_err(|e| format!("{}: {e}", cert.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{}: {e}", cert.display()))?;
    if certs.is_empty() {
        return Err(format!("{}: no certificate", cert.display()));
    }
    let key = PrivateKeyDer::from_pem_file(key).map_err(|e| format!("{}: {e}", key.display()))?;
    rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("certificate and key: {e}"))
}

/// The keys of an allow file.
///
/// # Errors
/// Not readable; a line is not 64 hex digits.
pub fn read_allow_file(path: &Path) -> Result<BTreeSet<[u8; 32]>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut keys = BTreeSet::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let key = iroh_base::PublicKey::from_str(line).map_err(|_| {
            format!(
                "{}:{}: not a network key",
                path.display(),
                n.saturating_add(1)
            )
        })?;
        keys.insert(*key.as_bytes());
    }
    Ok(keys)
}

use std::str::FromStr as _;

/// Lets in only the keys of a file, read again every minute.
#[derive(Debug, Clone)]
pub struct AllowList {
    keys: Arc<RwLock<BTreeSet<[u8; 32]>>>,
}

impl AllowList {
    /// Reads the file now and starts re-reading it.
    ///
    /// # Errors
    /// The file is not valid now.
    pub fn start(path: PathBuf) -> Result<Self, String> {
        let list = Self {
            keys: Arc::new(RwLock::new(read_allow_file(&path)?)),
        };
        let keys = Arc::downgrade(&list.keys);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(ALLOW_RELOAD).await;
                let Some(keys) = keys.upgrade() else {
                    break;
                };
                match read_allow_file(&path) {
                    Ok(k) => {
                        *keys
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = k;
                    }
                    Err(e) => tracing::warn!("allow file kept as it was: {e}"),
                }
            }
        });
        Ok(list)
    }

    /// Whether a key may use the relay.
    #[must_use]
    pub fn allows(&self, key: &[u8; 32]) -> bool {
        self.keys
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(key)
    }
}

impl AccessControl for AllowList {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        if self.allows(request.endpoint_id().as_bytes()) {
            Access::Allow
        } else {
            Access::Deny {
                reason: Some("not on this relay's list".into()),
            }
        }
    }
}

/// The server configuration from the settings.
///
/// # Errors
/// Certificates or the allow file cannot be read.
pub fn server_config(s: &Settings) -> Result<ServerConfig, String> {
    s.check()?;
    let mut relay = RelayConfig::new(s.http);
    relay.relay_urls = Some(s.relay_urls()?);
    relay.key_cache_capacity = Some(10_000);
    if let Some(t) = &s.tls {
        let cert = match (&t.cert_file, &t.key_file, &t.acme) {
            (Some(c), Some(k), _) => CertConfig::Manual {
                server_config: tls_from_files(c, k)?,
            },
            (_, _, Some(a)) => {
                std::fs::create_dir_all(&a.cache_dir)
                    .map_err(|e| format!("{}: {e}", a.cache_dir.display()))?;
                CertConfig::LetsEncrypt {
                    acme_config: AcmeConfig::letsencrypt(!a.staging)
                        .domains(a.domains.clone())
                        .contact(a.contact.clone())
                        .cache_path(a.cache_dir.clone()),
                    server_config_builder: rustls::ServerConfig::builder_with_provider(provider())
                        .with_safe_default_protocol_versions()
                        .map_err(|e| e.to_string())?
                        .with_no_client_auth(),
                }
            }
            _ => return Err("[tls]: either cert_file and key_file, or [tls.acme]".into()),
        };
        relay.tls = Some(TlsConfig::new(t.https, cert));
    }
    let mut limits = Limits::default();
    if let Some(bps) = s.limits.bytes_per_second.and_then(NonZeroU32::new) {
        let mut l = ClientRateLimit::new(bps);
        l.max_burst_bytes = s.limits.burst_bytes.and_then(NonZeroU32::new);
        limits.client_rx = Some(l);
    }
    limits.accept_conn_limit = s.limits.accept_per_second;
    limits.accept_conn_burst = s.limits.accept_burst;
    relay.limits = limits;
    relay.access = match &s.allow_file {
        Some(p) => Arc::new(AllowList::start(p.clone())?),
        None => Arc::new(AllowAll),
    };
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    config.quic = s.quic.map(QuicConfig::new);
    Ok(config)
}

/// Starts the relay.
///
/// # Errors
/// The configuration does not hold; a port cannot be bound.
pub async fn spawn(s: &Settings) -> Result<Server, String> {
    Server::spawn(server_config(s)?)
        .await
        .map_err(|e| e.to_string())
}
