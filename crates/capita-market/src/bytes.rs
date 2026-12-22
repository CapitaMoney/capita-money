// SPDX-License-Identifier: AGPL-3.0-only
//! The byte helpers of the chat (`capita_chat::codec`), and the few the
//! market needs besides. All integers little-endian.

pub(crate) use capita_chat::codec::{put_long, put_short, Reader};

use crate::Fault;

pub(crate) fn u64_of(r: &mut Reader<'_>, what: &'static str) -> Result<u64, Fault> {
    Ok(u64::from_le_bytes(r.array(what)?))
}

pub(crate) fn text_of(r: &mut Reader<'_>, what: &'static str) -> Result<String, Fault> {
    String::from_utf8(r.short(what)?.to_vec()).map_err(|_| Fault::Malformed(what))
}

pub(crate) fn put_text(out: &mut Vec<u8>, text: &str, what: &'static str) -> Result<(), Fault> {
    Ok(put_short(out, text.as_bytes(), what)?)
}

/// A yes or no as one byte; anything else is no format of ours.
pub(crate) fn flag(r: &mut Reader<'_>, what: &'static str) -> Result<bool, Fault> {
    match r.u8(what)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Fault::Malformed(what)),
    }
}
