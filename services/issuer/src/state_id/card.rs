// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The German online identity card: this service speaks to an eID server
//! (BSI TR-03130 part 1, version 2.4.0), which reads the card together with
//! the person's `AusweisApp` (TR-03124). Card and PIN never come here.
//!
//! 1. The phone opens [`link`]; the `AusweisApp` fetches [`Card::token`]:
//!    this service opens a session at the eID server (`useID`) and hands its
//!    key on.
//! 2. The person agrees and types the PIN; app and eID server do the rest.
//! 3. The person's browser comes back; [`Card::result`] asks the eID server
//!    (`getResult`) for the three statements.
//!
//! Vermutung (Claude, ungeprüft): which parts of the messages an eID server
//! wants signed stands in a file (WSDL) that could not be read; signed here
//! are body and time, as is usual. To be tried with a test server.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openssl::pkey::{PKey, Private, Public};
use openssl::x509::{X509NameRef, X509};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::Deserialize;

use super::xml::{signed, verified, Element, DSIG, WSSE};
use super::{utc, Claims, Unfit};

const EID: &str = "http://bsi.bund.de/eID/";
const DSS: &str = "urn:oasis:names:tc:dss:1.0:core:schema";
const OK: &str = "http://www.bsi.bund.de/ecard/api/1.1/resultmajor#ok";
const MINOR: &str = "http://www.bsi.bund.de/eid/server/2.0/resultminor/";
/// Largest message read.
const MOST: u64 = 256 * 1024;
/// How long a signed message holds, in seconds.
const HOLDS: u64 = 300;

/// `[checks.eid]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardConfig {
    /// This service as phones reach it: `https://…`, no slash at the end.
    pub url: String,
    /// Where the person goes back to: the address of the app.
    pub app: String,
    /// The eID server's interface.
    pub server: String,
    /// Its certificate for signatures (PEM).
    pub server_certificate_file: PathBuf,
    /// The root its TLS certificate hangs on (PEM).
    pub server_root_file: PathBuf,
    /// This service's certificate and key for signatures (PEM, RSA).
    pub certificate_file: PathBuf,
    /// The key.
    pub key_file: PathBuf,
    /// This service's certificate and key for the connection (PEM).
    pub tls_certificate_file: PathBuf,
    /// The key.
    pub tls_key_file: PathBuf,
    /// Where the `AusweisApp` finds the eID server, if the server does not
    /// say so itself.
    #[serde(default)]
    pub card_address: Option<String>,
    /// Most sessions opened at the eID server on one day, of all people
    /// together: whoever plays with this service must not run up its bill.
    pub daily_sessions: u32,
}

/// Sends a message to the eID server and brings the answer.
pub type Send_ = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// The eID server, as this service uses it.
pub struct Card {
    send: Send_,
    key: PKey<Private>,
    about: String,
    server: PKey<Public>,
    address: Option<String>,
    most: u32,
    /// The day and how many sessions were opened on it.
    opened: Mutex<(u64, u32)>,
}

/// A session at the eID server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// Its name there.
    pub id: String,
    key_name: String,
    key: String,
    address: String,
}

/// The address that opens the `AusweisApp` with the token at `token`.
/// `phone`: on this same phone; else on a computer.
#[must_use]
pub fn link(token: &str, phone: bool) -> String {
    format!(
        "{}://127.0.0.1:24727/eID-Client?tcTokenURL={}",
        if phone { "eid" } else { "http" },
        crate::checks::escape(token)
    )
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

impl Card {
    /// Reads certificates and keys.
    ///
    /// # Errors
    /// Which of them is missing or does not fit.
    pub fn load(config: &CardConfig) -> Result<Self, String> {
        let agent = connection(config)?;
        let address = config.server.clone();
        if !address.starts_with("https://") {
            return Err("[checks.eid] server: an https address is needed".into());
        }
        let send: Send_ = Box::new(move |message| {
            let answer = agent
                .post(&address)
                .set("content-type", "text/xml; charset=utf-8")
                .set("soapaction", "\"\"")
                .send_string(message);
            // An error of SOAP comes with 500 and is read all the same.
            let answer = match answer {
                Ok(a) | Err(ureq::Error::Status(500, a)) => a,
                Err(e) => return Err(e.to_string()),
            };
            let mut text = String::new();
            answer
                .into_reader()
                .take(MOST)
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())?;
            Ok(text)
        });
        let certificate = |path: &Path| {
            X509::from_pem(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
        };
        let key = PKey::private_key_from_pem(&read(&config.key_file)?)
            .map_err(|e| format!("{}: {e}", config.key_file.display()))?;
        Self::new(
            send,
            &certificate(&config.certificate_file)?,
            key,
            &certificate(&config.server_certificate_file)?,
            config.card_address.clone(),
            config.daily_sessions,
        )
    }

    /// From its parts.
    ///
    /// # Errors
    /// Key and certificate do not belong together, or are not RSA.
    pub fn new(
        send: Send_,
        own: &X509,
        key: PKey<Private>,
        server: &X509,
        address: Option<String>,
        most: u32,
    ) -> Result<Self, String> {
        let fits = own.public_key().is_ok_and(|p| p.public_eq(&key));
        if !fits || key.rsa().is_err() {
            return Err(
                "[checks.eid] certificate and key do not belong together, or are not RSA".into(),
            );
        }
        let server = server.public_key().map_err(|e| e.to_string())?;
        if server.rsa().is_err() {
            return Err("[checks.eid] the eID server's certificate is not RSA".into());
        }
        let serial = own
            .serial_number()
            .to_bn()
            .and_then(|n| n.to_dec_str())
            .map_err(|e| e.to_string())?;
        let about = format!(
            r#"<wsse:SecurityTokenReference xmlns:wsse="{WSSE}"><ds:X509Data xmlns:ds="{DSIG}"><ds:X509IssuerSerial><ds:X509IssuerName>{}</ds:X509IssuerName><ds:X509SerialNumber>{serial}</ds:X509SerialNumber></ds:X509IssuerSerial></ds:X509Data></wsse:SecurityTokenReference>"#,
            escaped(&name(own.issuer_name()))
        );
        Ok(Self {
            send,
            key,
            about,
            server,
            address,
            most,
            opened: Mutex::new((0, 0)),
        })
    }

    /// Asks the eID server and reads what it signed.
    fn ask(&self, question: &str, answer: &str, now: u64) -> Result<Element, Unfit> {
        let later = |why: &str| Unfit::Later(format!("eID server: {why}"));
        let until = utc(now.saturating_add(HOLDS));
        let message =
            signed(question, &utc(now), &until, &self.key, &self.about).map_err(|e| later(&e))?;
        let text = (self.send)(&message).map_err(|e| later(&e))?;
        let body =
            verified(&text, &self.server).ok_or_else(|| later("the answer is not signed by it"))?;
        body.child(EID, answer)
            .cloned()
            .ok_or_else(|| later("not the answer to the question"))
    }

    /// `useID`: opens a session for name and date of birth.
    ///
    /// # Errors
    /// [`Unfit::Later`].
    pub fn open(&self, now: u64) -> Result<Session, Unfit> {
        {
            let mut opened = self
                .opened
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if opened.0 != now / 86_400 {
                *opened = (now / 86_400, 0);
            }
            if opened.1 >= self.most {
                return Err(Unfit::Later("the day's sessions are used up".into()));
            }
            opened.1 = opened.1.saturating_add(1);
        }
        let wanted: String = ["GivenNames", "FamilyNames", "DateOfBirth"]
            .iter()
            .map(|n| format!("<eid:{n}>REQUIRED</eid:{n}>"))
            .collect();
        let question = format!(
            r#"<eid:useIDRequest xmlns:eid="{EID}"><eid:UseOperations>{wanted}</eid:UseOperations></eid:useIDRequest>"#
        );
        let answer = self.ask(&question, "useIDResponse", now)?;
        let later = |why: &str| Unfit::Later(format!("eID server: {why}"));
        if let Err(why) = fine(&answer) {
            return Err(later(&why));
        }
        let text = |of: Option<&Element>, name: &str| {
            of.and_then(|e| e.child(EID, name))
                .and_then(Element::text)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| later("a part of the session is missing"))
        };
        let key = answer.child(EID, "PSK");
        let address = answer
            .child(EID, "eCardServerAddress")
            .and_then(Element::text)
            .filter(|a| !a.is_empty())
            .or_else(|| self.address.clone())
            .filter(|a| a.starts_with("https://"))
            .ok_or_else(|| later("no address for the AusweisApp"))?;
        Ok(Session {
            id: text(answer.child(EID, "Session"), "ID")?,
            key_name: text(key, "ID")?,
            key: text(key, "Key")?,
            address,
        })
    }

    /// `getResult`: whom the card is of. `count`: rises with every question
    /// about this session, from 1. `Ok(None)`: not finished yet.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn result(&self, session: &str, count: u32, now: u64) -> Result<Option<Claims>, Unfit> {
        let question = format!(
            r#"<eid:getResultRequest xmlns:eid="{EID}"><eid:Session><eid:ID>{}</eid:ID></eid:Session><eid:RequestCounter>{count}</eid:RequestCounter></eid:getResultRequest>"#,
            escaped(session)
        );
        let answer = self.ask(&question, "getResultResponse", now)?;
        if let Err(why) = fine(&answer) {
            return match why.strip_prefix(MINOR).unwrap_or(&why) {
                "getResult#noResultYet" => Ok(None),
                "getResult#invalidDocument" | "getResult#deniedDocument" => Err(Unfit::Revoked),
                "common#internalError" | "getResult#invalidCounter" => {
                    Err(Unfit::Later(format!("eID server: {why}")))
                }
                // Broken off by the person, or the session is over.
                _ => Err(Unfit::Declined),
            };
        }
        let data = answer.child(EID, "PersonalData").ok_or(Unfit::Missing)?;
        let text = |name: &str| {
            data.child(EID, name)
                .and_then(Element::text)
                .filter(|t| !t.is_empty())
                .ok_or(Unfit::Missing)
        };
        let born = data
            .child(EID, "DateOfBirth")
            .and_then(|d| d.child(EID, "DateString"))
            .and_then(Element::text)
            .ok_or(Unfit::Missing)?;
        // Eight places; unknown parts are blanks and make no whole date.
        let born = match (born.get(..4), born.get(4..6), born.get(6..8), born.len()) {
            (Some(year), Some(month), Some(day), 8) => format!("{year}-{month}-{day}"),
            _ => return Err(Unfit::Birthday),
        };
        Ok(Some(Claims {
            family: text("FamilyNames")?,
            given: text("GivenNames")?,
            born,
            status: None,
            lives: None,
        }))
    }

    /// What the `AusweisApp` fetches: where the eID server is, the key, and
    /// where the browser goes afterwards.
    #[must_use]
    pub fn token(session: &Session, back: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><TCTokenType><ServerAddress>{}</ServerAddress><SessionIdentifier>{}</SessionIdentifier><RefreshAddress>{back}</RefreshAddress><CommunicationErrorAddress>{back}</CommunicationErrorAddress><Binding>urn:liberty:paos:2006-08</Binding><PathSecurity-Protocol>urn:ietf:rfc:4279</PathSecurity-Protocol><PathSecurity-Parameters><PSK>{}</PSK></PathSecurity-Parameters></TCTokenType>"#,
            escaped(&session.address),
            escaped(&session.key_name),
            escaped(&session.key),
            back = escaped(back),
        )
    }
}

/// Whether the eID server did what was asked; else its word for why not.
fn fine(answer: &Element) -> Result<(), String> {
    let result = answer.child(DSS, "Result");
    // The guideline's own examples leave the namespace out.
    let word = |name: &str| {
        let inside = result?;
        inside
            .child(DSS, name)
            .or_else(|| inside.child("", name))?
            .text()
    };
    match word("ResultMajor") {
        Some(major) if major == OK => Ok(()),
        _ => Err(word("ResultMinor").unwrap_or_else(|| "refused".into())),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A name in a certificate as text (RFC 2253): the last part first.
fn name(name: &X509NameRef) -> String {
    let mut parts: Vec<String> = name
        .entries()
        .map(|e| {
            let value = e.data().to_string().unwrap_or_default();
            let mut out = String::new();
            let last = value.chars().count().saturating_sub(1);
            for (at, c) in value.chars().enumerate() {
                let edge = (c == ' ' && (at == 0 || at == last)) || (c == '#' && at == 0);
                if edge || matches!(c, ',' | '+' | '"' | '\\' | '<' | '>' | ';') {
                    out.push('\\');
                }
                out.push(c);
            }
            let kind = e.object().nid().short_name().unwrap_or("?").to_owned();
            format!("{kind}={out}")
        })
        .collect();
    parts.reverse();
    parts.join(",")
}

/// The connection: both sides show certificates; only the one root counts.
fn connection(config: &CardConfig) -> Result<ureq::Agent, String> {
    let certificates = |path: &Path| {
        CertificateDer::pem_slice_iter(&read(path)?)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let mut roots = rustls::RootCertStore::empty();
    for root in certificates(&config.server_root_file)? {
        roots.add(root).map_err(|e| e.to_string())?;
    }
    let key = PrivateKeyDer::from_pem_slice(&read(&config.tls_key_file)?)
        .map_err(|e| format!("{}: {e}", config.tls_key_file.display()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_client_auth_cert(certificates(&config.tls_certificate_file)?, key)
        .map_err(|e| format!("[checks.eid] certificate for the connection: {e}"))?;
    Ok(ureq::AgentBuilder::new()
        .tls_config(Arc::new(tls))
        .https_only(true)
        .redirects(0)
        .timeout(Duration::from_secs(20))
        .build())
}
