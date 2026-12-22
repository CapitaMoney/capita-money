// SPDX-License-Identifier: AGPL-3.0-only
//! „What is my address?“ – for video calls (ADR 0072).
//!
//! A phone behind a home router does not know under which address others
//! see it; without that, two phones in two homes find no way to each other.
//! This answers that one question (STUN binding, RFC 8489) and nothing
//! else: no picture or sound passes here, nothing is kept, and who asks is
//! not told apart from anybody else. The answer is hardly longer than the
//! question, so it is of no use for flooding somebody with answers.

use std::net::{IpAddr, SocketAddr};

use tokio::net::UdpSocket;

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const HEADER: usize = 20;
/// Longest question looked at.
const MAX: usize = 548;

/// The answer to a question from `from`; `None`: it is none.
#[must_use]
pub fn answer(question: &[u8], from: SocketAddr) -> Option<Vec<u8>> {
    let (header, rest) = question.split_at_checked(HEADER)?;
    let (kind, header) = header.split_at_checked(2)?;
    let (length, id) = header.split_at_checked(2)?;
    let length = usize::from(u16::from_be_bytes(length.try_into().ok()?));
    if kind != [0, 1] || length != rest.len() || !id.starts_with(&COOKIE) {
        return None;
    }
    // XOR-MAPPED-ADDRESS: the address hidden from routers that rewrite
    // addresses they find in packets.
    let port = from.port() ^ 0x2112;
    let (family, address) = match from.ip().to_canonical() {
        IpAddr::V4(a) => (1, a.octets().to_vec()),
        IpAddr::V6(a) => (2, a.octets().to_vec()),
    };
    let size = u16::try_from(address.len()).ok()?.checked_add(4)?;
    let mut out = vec![1, 1];
    out.extend_from_slice(&size.checked_add(4)?.to_be_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(&[0, 0x20]);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(&[0, family]);
    out.extend_from_slice(&port.to_be_bytes());
    out.extend(address.iter().zip(id).map(|(a, i)| a ^ i));
    Some(out)
}

/// Answers on `socket` until the program ends.
pub async fn serve(socket: UdpSocket) {
    let mut buffer = [0u8; MAX];
    loop {
        match socket.recv_from(&mut buffer).await {
            Ok((n, from)) => {
                if let Some(out) = buffer.get(..n).and_then(|q| answer(q, from)) {
                    let _ = socket.send_to(&out, from).await;
                }
            }
            // An earlier answer reached nobody; not to spin if it lasts.
            Err(e) => {
                tracing::debug!("stun: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }
}
