// SPDX-License-Identifier: AGPL-3.0-only
//! Photos of offers. The app makes them small and writes them anew, which
//! drops what the camera noted (when, where, whose phone). A host checks
//! that: a photo that still carries such notes is refused, so that no app
//! publishes by mistake where somebody lives.

use crate::Fault;

/// Checks a photo's bytes: a JPEG or WebP without the camera's notes.
///
/// # Errors
/// [`Fault::Field`] „photo" for another format, „photo-notes" for notes.
pub fn check(bytes: &[u8]) -> Result<(), Fault> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        return jpeg(bytes.get(2..).unwrap_or_default());
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp(bytes.get(12..).unwrap_or_default());
    }
    Err(Fault::Field("photo"))
}

/// The segments before the picture itself. Notes stand in APP1 (Exif, XMP),
/// APP13 (IPTC) and comments; APP0 (JFIF), APP2 (colours) and APP14 say
/// nothing about the person.
fn jpeg(mut rest: &[u8]) -> Result<(), Fault> {
    let bad = Fault::Field("photo");
    loop {
        let (head, tail) = rest.split_at_checked(4).ok_or(bad.clone())?;
        let &[0xff, marker, high, low] = head else {
            return Err(bad);
        };
        match marker {
            // The picture begins.
            0xda => return Ok(()),
            0xe0 | 0xe2 | 0xee | 0xc0..=0xcf | 0xdb | 0xdd => {}
            0xe1..=0xef | 0xfe => return Err(Fault::Field("photo-notes")),
            _ => return Err(bad),
        }
        let len = usize::from(u16::from_be_bytes([high, low]));
        let skip = len.checked_sub(2).ok_or(bad.clone())?;
        rest = tail.get(skip..).ok_or(bad.clone())?;
    }
}

fn webp(mut rest: &[u8]) -> Result<(), Fault> {
    let bad = Fault::Field("photo");
    let mut picture = false;
    while !rest.is_empty() {
        let (head, tail) = rest.split_at_checked(8).ok_or(bad.clone())?;
        let (name, size) = head.split_at_checked(4).ok_or(bad.clone())?;
        match name {
            b"VP8 " | b"VP8L" => picture = true,
            b"VP8X" | b"ALPH" | b"ICCP" => {}
            b"EXIF" | b"XMP " => return Err(Fault::Field("photo-notes")),
            _ => return Err(bad),
        }
        let size = <[u8; 4]>::try_from(size).map_err(|_| bad.clone())?;
        let size = usize::try_from(u32::from_le_bytes(size)).map_err(|_| bad.clone())?;
        // Chunks are filled up to an even length.
        let skip = size.checked_add(size % 2).ok_or(bad.clone())?;
        rest = tail.get(skip..).ok_or(bad.clone())?;
    }
    if picture {
        Ok(())
    } else {
        Err(bad)
    }
}
