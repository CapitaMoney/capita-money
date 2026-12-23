// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! As much of XML as the interface of an eID server needs: a small strict
//! reader, the one canonical way of writing (Exclusive XML
//! Canonicalization 1.0), and signatures over parts of a SOAP message.
//!
//! Whoever reads a signed message takes only what [`verified`] gives back –
//! the very element that was signed – never the message itself: else a
//! signed part could be moved aside and a forged one put in its place.

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private, Public};
use openssl::sign::{Signer, Verifier};
use quick_xml::events::Event;
use quick_xml::Reader;

/// Namespaces.
pub const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
/// XML signatures.
pub const DSIG: &str = "http://www.w3.org/2000/09/xmldsig#";
/// Web services security.
pub const WSSE: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd";
/// Its names and times.
pub const WSU: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd";
const EXCLUSIVE: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
const RSA_SHA256: &str = "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256";
const SHA256: &str = "http://www.w3.org/2001/04/xmlenc#sha256";

/// Deepest nesting, most elements.
const MOST_DEEP: usize = 32;
const MOST_ELEMENTS: usize = 2_000;

/// An element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    /// Prefix as written, may be empty.
    prefix: String,
    /// Name without prefix.
    pub name: String,
    /// Namespaces in force here, by prefix.
    scope: BTreeMap<String, String>,
    /// Attributes: prefix, name, value.
    attributes: Vec<(String, String, String)>,
    /// What is inside.
    inside: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Element(Element),
    Text(String),
}

fn split(name: &str) -> Option<(String, String)> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    (!local.is_empty() && !local.contains(':')).then(|| (prefix.to_owned(), local.to_owned()))
}

/// Resolves the few references that need no definition.
fn plain(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (name, after) = after.split_once(';')?;
        match name {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            number => {
                let number = number.strip_prefix('#')?;
                let code = number.strip_prefix('x').map_or_else(
                    || number.parse::<u32>().ok(),
                    |hex| u32::from_str_radix(hex, 16).ok(),
                )?;
                out.push(char::from_u32(code)?);
            }
        }
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// Line ends as XML counts them.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl Element {
    /// Reads a document. `None`: broken, too big, or with things that have
    /// no place in a message (definitions of its own, instructions).
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let mut reader = Reader::from_str(text);
        let mut open: Vec<Self> = Vec::new();
        let mut done: Option<Self> = None;
        let mut count = 0usize;
        loop {
            let event = reader.read_event().ok()?;
            let (start, empty) = match &event {
                Event::Start(e) => (Some(e), false),
                Event::Empty(e) => (Some(e), true),
                _ => (None, false),
            };
            if let Some(start) = start {
                count = count.checked_add(1)?;
                if done.is_some() || count > MOST_ELEMENTS || open.len() >= MOST_DEEP {
                    return None;
                }
                let element = Self::begin(start, open.last())?;
                if empty {
                    Self::end(element, &mut open, &mut done);
                } else {
                    open.push(element);
                }
                continue;
            }
            let words = match event {
                Event::End(_) => {
                    let element = open.pop()?;
                    Self::end(element, &mut open, &mut done);
                    continue;
                }
                Event::Text(t) => plain(&lines(&t))?,
                Event::CData(t) => lines(&t),
                Event::GeneralRef(r) => plain(&format!("&{};", &*r))?,
                Event::Comment(_) | Event::Decl(_) => continue,
                Event::Eof => break,
                _ => return None,
            };
            match open.last_mut() {
                Some(parent) => match parent.inside.last_mut() {
                    Some(Node::Text(before)) => before.push_str(&words),
                    _ => parent.inside.push(Node::Text(words)),
                },
                None if words.trim().is_empty() => {}
                None => return None,
            }
        }
        open.is_empty().then_some(done)?
    }

    fn begin(start: &quick_xml::events::BytesStart<'_>, parent: Option<&Self>) -> Option<Self> {
        let (prefix, name) = split(start.name().as_ref())?;
        let mut scope = parent.map(|p| p.scope.clone()).unwrap_or_default();
        let mut attributes: Vec<(String, String, String)> = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.ok()?;
            let (before, local) = split(attribute.key.as_ref())?;
            // White space in a value counts as spaces, written ones as they are.
            let raw = lines(&attribute.value).replace(['\n', '\t'], " ");
            if raw.contains('<') {
                return None;
            }
            let value = plain(&raw)?;
            match (before.as_str(), local.as_str()) {
                ("", "xmlns") => {
                    scope.insert(String::new(), value);
                }
                ("xmlns", _) if value.is_empty() || local == "xml" || local == "xmlns" => {
                    return None
                }
                ("xmlns", _) => {
                    scope.insert(local, value);
                }
                _ => attributes.push((before, local, value)),
            }
        }
        let element = Self {
            prefix,
            name,
            scope,
            attributes,
            inside: Vec::new(),
        };
        let known = |p: &String| p.is_empty() || p == "xml" || element.scope.contains_key(p);
        let named: std::collections::BTreeSet<_> = element
            .attributes
            .iter()
            .map(|(p, n, _)| (element.space_of(p, true), n))
            .collect();
        let once = named.len() == element.attributes.len();
        (once && known(&element.prefix) && element.attributes.iter().all(|(p, _, _)| known(p)))
            .then_some(element)
    }

    fn end(element: Self, open: &mut [Self], done: &mut Option<Self>) {
        match open.last_mut() {
            Some(parent) => parent.inside.push(Node::Element(element)),
            None => *done = Some(element),
        }
    }

    fn space_of(&self, prefix: &str, attribute: bool) -> &str {
        match prefix {
            // An attribute without a prefix is in no namespace.
            "" if attribute => "",
            "xml" => "http://www.w3.org/XML/1998/namespace",
            _ => self.scope.get(prefix).map_or("", String::as_str),
        }
    }

    /// Whether it has this name in this namespace.
    #[must_use]
    pub fn is(&self, space: &str, name: &str) -> bool {
        self.name == name && self.space_of(&self.prefix, false) == space
    }

    /// The elements directly inside.
    pub fn children(&self) -> impl Iterator<Item = &Self> {
        self.inside.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The one element of this name directly inside; `None` for none, or
    /// two.
    #[must_use]
    pub fn child(&self, space: &str, name: &str) -> Option<&Self> {
        let mut found = self.children().filter(|e| e.is(space, name));
        let one = found.next()?;
        found.next().is_none().then_some(one)
    }

    /// The text of an element without elements inside, trimmed.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        let mut out = String::new();
        for node in &self.inside {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Element(_) => return None,
            }
        }
        Some(out.trim().to_owned())
    }

    /// An attribute's value.
    #[must_use]
    pub fn attribute(&self, space: &str, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(p, n, _)| n == name && self.space_of(p, true) == space)
            .map(|(_, _, v)| v.as_str())
    }

    /// How many elements in here, this one included, carry the name `id`.
    fn carrying(&self, id: &str) -> usize {
        let own = ["Id", "ID", "id"].iter().any(|n| {
            self.attributes
                .iter()
                .any(|(_, name, value)| name == n && value == id)
        });
        self.children()
            .map(|c| c.carrying(id))
            .fold(usize::from(own), usize::saturating_add)
    }

    /// The canonical text of this element. `also`: prefixes whose
    /// namespaces are written although nothing here uses them.
    #[must_use]
    pub fn canonical(&self, also: &[String]) -> String {
        let mut out = String::new();
        self.write(&BTreeMap::new(), also, &mut out);
        out
    }

    fn write(&self, written: &BTreeMap<String, String>, also: &[String], out: &mut String) {
        let mut written = written.clone();
        let tag = if self.prefix.is_empty() {
            self.name.clone()
        } else {
            format!("{}:{}", self.prefix, self.name)
        };
        out.push('<');
        out.push_str(&tag);
        let mut needed: std::collections::BTreeSet<&str> = [self.prefix.as_str()].into();
        needed.extend(
            self.attributes
                .iter()
                .map(|(p, _, _)| p.as_str())
                .filter(|p| !p.is_empty()),
        );
        needed.extend(
            also.iter()
                .map(String::as_str)
                .filter(|p| self.scope.contains_key(*p)),
        );
        needed.remove("xml");
        for prefix in needed {
            let space = self.scope.get(prefix).map_or("", String::as_str);
            let before = written.get(prefix).map_or("", String::as_str);
            if space == before {
                continue;
            }
            out.push_str(" xmlns");
            if !prefix.is_empty() {
                out.push(':');
                out.push_str(prefix);
            }
            out.push_str("=\"");
            value(space, out);
            out.push('"');
            written.insert(prefix.to_owned(), space.to_owned());
        }
        let mut attributes: Vec<_> = self.attributes.iter().collect();
        attributes.sort_by_key(|(p, n, _)| (self.space_of(p, true), n));
        for (prefix, name, text) in attributes {
            out.push(' ');
            if !prefix.is_empty() {
                out.push_str(prefix);
                out.push(':');
            }
            out.push_str(name);
            out.push_str("=\"");
            value(text, out);
            out.push('"');
        }
        out.push('>');
        for node in &self.inside {
            match node {
                Node::Element(e) => e.write(&written, also, out),
                Node::Text(t) => {
                    for c in t.chars() {
                        match c {
                            '&' => out.push_str("&amp;"),
                            '<' => out.push_str("&lt;"),
                            '>' => out.push_str("&gt;"),
                            '\r' => out.push_str("&#xD;"),
                            c => out.push(c),
                        }
                    }
                }
            }
        }
        out.push_str("</");
        out.push_str(&tag);
        out.push('>');
    }
}

/// An attribute's value, canonical.
fn value(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            c => out.push(c),
        }
    }
}

/// A SOAP message with `body` inside, signed: body and time. `about`: how
/// the receiver finds the signer's certificate (`KeyInfo`'s content).
///
/// # Errors
/// The key cannot sign, or `body` is no XML.
pub fn signed(
    body: &str,
    created: &str,
    expires: &str,
    key: &PKey<Private>,
    about: &str,
) -> Result<String, String> {
    let time = format!(
        r#"<wsu:Timestamp xmlns:wsu="{WSU}" wsu:Id="time"><wsu:Created>{created}</wsu:Created><wsu:Expires>{expires}</wsu:Expires></wsu:Timestamp>"#
    );
    let body = format!(
        r#"<soapenv:Body xmlns:soapenv="{SOAP}" xmlns:wsu="{WSU}" wsu:Id="body">{body}</soapenv:Body>"#
    );
    let mut references = String::new();
    for (id, part) in [("time", &time), ("body", &body)] {
        let part = Element::read(part).ok_or("a part of the message is no XML")?;
        let digest = STANDARD.encode(openssl::sha::sha256(part.canonical(&[]).as_bytes()));
        references.push_str(&format!(
            r##"<ds:Reference URI="#{id}"><ds:Transforms><ds:Transform Algorithm="{EXCLUSIVE}"></ds:Transform></ds:Transforms><ds:DigestMethod Algorithm="{SHA256}"></ds:DigestMethod><ds:DigestValue>{digest}</ds:DigestValue></ds:Reference>"##
        ));
    }
    let info = format!(
        r#"<ds:SignedInfo xmlns:ds="{DSIG}"><ds:CanonicalizationMethod Algorithm="{EXCLUSIVE}"></ds:CanonicalizationMethod><ds:SignatureMethod Algorithm="{RSA_SHA256}"></ds:SignatureMethod>{references}</ds:SignedInfo>"#
    );
    let canonical = Element::read(&info)
        .ok_or("the signature is no XML")?
        .canonical(&[]);
    let sign = || -> Result<Vec<u8>, openssl::error::ErrorStack> {
        Signer::new(MessageDigest::sha256(), key)?.sign_oneshot_to_vec(canonical.as_bytes())
    };
    let signature = STANDARD.encode(sign().map_err(|e| e.to_string())?);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><soapenv:Envelope xmlns:soapenv="{SOAP}"><soapenv:Header><wsse:Security xmlns:wsse="{WSSE}" soapenv:mustUnderstand="1">{time}<ds:Signature xmlns:ds="{DSIG}">{info}<ds:SignatureValue>{signature}</ds:SignatureValue><ds:KeyInfo>{about}</ds:KeyInfo></ds:Signature></wsse:Security></soapenv:Header>{body}</soapenv:Envelope>"#
    ))
}

/// The body of a SOAP message, if `key` signed exactly this body. What the
/// message says about its signer is not asked: the one key is known.
#[must_use]
pub fn verified(text: &str, key: &PKey<Public>) -> Option<Element> {
    let envelope = Element::read(text).filter(|e| e.is(SOAP, "Envelope"))?;
    let body = envelope.child(SOAP, "Body")?;
    let id = body.attribute(WSU, "Id").filter(|id| !id.is_empty())?;
    if envelope.carrying(id) != 1 {
        return None;
    }
    let signature = envelope
        .child(SOAP, "Header")?
        .child(WSSE, "Security")?
        .child(DSIG, "Signature")?;
    let info = signature.child(DSIG, "SignedInfo")?;
    let algorithm = |of: &Element, name: &str| {
        let of = of.child(DSIG, name)?;
        Some((of.attribute("", "Algorithm")?.to_owned(), prefixes(of)))
    };
    let (kind, also) = algorithm(info, "CanonicalizationMethod")?;
    if kind != EXCLUSIVE || algorithm(info, "SignatureMethod")?.0 != RSA_SHA256 {
        return None;
    }
    let value = signature.child(DSIG, "SignatureValue")?.text()?;
    if !rsa(key, info.canonical(&also).as_bytes(), &unwrapped(&value)?)? {
        return None;
    }
    let wanted = format!("#{id}");
    let mut references = info
        .children()
        .filter(|e| e.is(DSIG, "Reference") && e.attribute("", "URI") == Some(&wanted));
    let (reference, None) = (references.next()?, references.next()) else {
        return None;
    };
    let transforms = reference.child(DSIG, "Transforms")?;
    let transform = transforms.child(DSIG, "Transform")?;
    if transforms.children().count() != 1
        || transform.attribute("", "Algorithm") != Some(EXCLUSIVE)
        || algorithm(reference, "DigestMethod")?.0 != SHA256
    {
        return None;
    }
    let digest = unwrapped(&reference.child(DSIG, "DigestValue")?.text()?)?;
    let is = openssl::sha::sha256(body.canonical(&prefixes(transform)).as_bytes());
    (digest == is).then(|| body.clone())
}

/// Base64 that may be broken into lines.
fn unwrapped(text: &str) -> Option<Vec<u8>> {
    let text: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    STANDARD.decode(text).ok()
}

/// `InclusiveNamespaces`: prefixes to write although unused.
fn prefixes(of: &Element) -> Vec<String> {
    of.child(EXCLUSIVE, "InclusiveNamespaces")
        .and_then(|e| e.attribute("", "PrefixList"))
        .unwrap_or_default()
        .split_whitespace()
        .map(|p| if p == "#default" { "" } else { p }.to_owned())
        .collect()
}

fn rsa(key: &PKey<Public>, message: &[u8], signature: &[u8]) -> Option<bool> {
    key.rsa().ok()?;
    let mut verifier = Verifier::new(MessageDigest::sha256(), key).ok()?;
    verifier.verify_oneshot(signature, message).ok()
}
