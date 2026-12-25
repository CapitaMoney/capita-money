// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! What a page of a PDF is drawn with: orders, drawings inside drawings,
//! photos.

use crate::{index, Refusal};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

/// Most drawings inside each other.
const DEEPEST: usize = 40;
/// Most drawings one page may show, those inside others counted each time.
const MOST: u64 = 2_000_000;
/// Most one stream of orders may unpack to.
const STREAM: usize = 256 * 1024 * 1024;
/// The same for all looks of one file together.
const ALL: usize = 128 * 1024 * 1024;

const fn parts(b: u8) -> bool {
    b.is_ascii_whitespace()
        || b == 0
        || matches!(
            b,
            b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'%'
        )
}

/// Orders of a page without the remarks in them, which nobody sees. Behind
/// a picture that stands among the orders nothing is changed: its dots may
/// look like anything.
#[must_use]
pub fn without_remarks(orders: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(orders.len());
    let mut at = 0usize;
    let mut deep = 0u32;
    while let Some(b) = orders.get(at) {
        let next = at.saturating_add(1);
        match b {
            b'\\' if deep > 0 => {
                out.push(*b);
                out.extend(orders.get(next));
                at = next.saturating_add(1);
                continue;
            }
            b'(' => deep = deep.saturating_add(1),
            b')' => deep = deep.saturating_sub(1),
            b'%' if deep == 0 => {
                let rest = orders.get(at..).unwrap_or_default();
                let end = rest.iter().position(|b| matches!(b, b'\n' | b'\r'));
                at = end.map_or(orders.len(), |e| at.saturating_add(e));
                continue;
            }
            b'B' if deep == 0
                && orders.get(next) == Some(&b'I')
                && at
                    .checked_sub(1)
                    .is_none_or(|b| orders.get(b).is_some_and(|b| parts(*b)))
                && orders.get(at.saturating_add(2)).is_none_or(|b| parts(*b)) =>
            {
                out.extend_from_slice(orders.get(at..).unwrap_or_default());
                break;
            }
            _ => {}
        }
        out.push(*b);
        at = next;
    }
    out
}

/// A photo as it is, without what the camera wrote beside it: place, time,
/// its number, small pictures; and without what lies behind its end.
///
/// # Errors
/// It is no JPEG.
pub fn jpeg(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let wrong = || Refusal::damaged("a photo in the file cannot be read");
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(wrong());
    }
    let mut out = vec![0xff, 0xd8];
    let mut at = 2usize;
    loop {
        // a mark may be filled up
        while bytes.get(at) == Some(&0xff) && bytes.get(at.saturating_add(1)) == Some(&0xff) {
            at = at.saturating_add(1);
        }
        let (Some(0xff), Some(mark)) = (bytes.get(at), bytes.get(at.saturating_add(1))) else {
            return Err(wrong());
        };
        let mark = *mark;
        if mark == 0xd9 {
            out.extend([0xff, 0xd9]);
            return Ok(out);
        }
        let from = at.saturating_add(2);
        let size = bytes
            .get(from..from.saturating_add(2))
            .and_then(|s| s.try_into().ok())
            .map(u16::from_be_bytes)
            .filter(|s| *s >= 2)
            .ok_or_else(wrong)?;
        let end = from.saturating_add(usize::from(size));
        let inside = bytes.get(from.saturating_add(2)..end).ok_or_else(wrong)?;
        let all = bytes.get(at..end).ok_or_else(wrong)?;
        match mark {
            // how large its dots are, without the small picture
            0xe0 if inside.starts_with(b"JFIF\0") && inside.len() >= 12 => {
                out.extend([0xff, 0xe0, 0, 16]);
                out.extend(inside.iter().take(12));
                out.extend([0, 0]);
            }
            // how its colours are mixed
            0xee if inside.starts_with(b"Adobe") => out.extend_from_slice(all),
            0xe0..=0xef | 0xfe => {}
            _ => out.extend_from_slice(all),
        }
        at = end;
        if mark == 0xda {
            // the dots, up to the next mark that is none of theirs
            let rest = bytes.get(at..).unwrap_or_default();
            let long = rest
                .windows(2)
                .position(|w| matches!(w, [0xff, m] if !matches!(m, 0 | 0xd0..=0xd7 | 0xff)));
            let Some(long) = long else {
                // cut off: programs show what there is
                out.extend_from_slice(rest);
                out.extend([0xff, 0xd9]);
                return Ok(out);
            };
            out.extend(rest.iter().take(long));
            at = at.saturating_add(long);
        }
    }
}

/// A picture in JPEG 2000 without the notes beside it.
///
/// # Errors
/// Boxes that do not fit.
pub fn jpeg_2000(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    // dots without boxes
    if bytes.starts_with(&[0xff, 0x4f]) {
        return Ok(bytes.to_vec());
    }
    let wrong = || Refusal::damaged("a picture in the file cannot be read");
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(head) = rest.get(..8) {
        let size = head.get(..4).and_then(|s| s.try_into().ok());
        let size = match u32::from_be_bytes(size.ok_or_else(wrong)?) {
            0 => rest.len(),
            1 => {
                let size = rest.get(8..16).and_then(|s| s.try_into().ok());
                index(u64::from_be_bytes(size.ok_or_else(wrong)?))
            }
            n => index(n.into()),
        };
        if size < 8 {
            return Err(wrong());
        }
        // some programs count a few bytes too many at the end
        let (one, more) = rest.split_at_checked(size).unwrap_or((rest, &[]));
        if !matches!(head.get(4..8), Some(b"xml " | b"uuid" | b"uinf")) {
            out.extend_from_slice(one);
        }
        rest = more;
    }
    Ok(out)
}

/// How often each name is drawn: `/Name Do`.
fn shown(orders: &[u8]) -> HashMap<Vec<u8>, u64> {
    let orders = without_remarks(orders);
    let mut out: HashMap<Vec<u8>, u64> = HashMap::new();
    let mut name: &[u8] = &[];
    let mut named = false;
    for word in orders.split_inclusive(|b| parts(*b)) {
        let end = word.last().copied().filter(|b| parts(*b));
        let bare = match end {
            Some(_) => word.split_last().map_or(word, |(_, w)| w),
            None => word,
        };
        if named {
            name = bare;
        } else if bare == b"Do" {
            let times = out.entry(unescaped(name)).or_insert(0);
            *times = times.saturating_add(1);
        }
        named = end == Some(b'/');
    }
    out
}

/// `/F#31` is `/F1`.
fn unescaped(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    let mut rest = name;
    while let Some((first, more)) = rest.split_first() {
        let sign = more
            .get(..2)
            .filter(|_| *first == b'#')
            .and_then(|two| std::str::from_utf8(two).ok())
            .and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(sign.unwrap_or(*first));
        rest = more.get(sign.map_or(0, |_| 2)..).unwrap_or_default();
    }
    out
}

/// Drawings by their names, wherever they stand.
type Names = HashMap<Vec<u8>, Vec<ObjectId>>;

struct Look<'a> {
    doc: &'a Document,
    /// For drawings that do not say what their names mean.
    everywhere: Names,
    /// How many each shows, and how deep they lie in each other.
    sizes: HashMap<ObjectId, (u64, usize)>,
    open: HashSet<ObjectId>,
    /// Bytes that may still be unpacked for all looks together: a small
    /// file must not cost a phone minutes.
    left: Cell<usize>,
}

impl<'a> Look<'a> {
    /// A stream unpacked, from the common budget.
    fn unpack(&self, stream: &Stream) -> Option<Vec<u8>> {
        let left = self.left.get();
        match stream.decompressed_content_with_limit(left.min(STREAM)) {
            Ok(all) => {
                self.left.set(left.saturating_sub(all.len()));
                Some(all)
            }
            Err(lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded {
                ..
            })) => {
                self.left.set(0);
                None
            }
            Err(_) => None,
        }
    }

    /// The orders of a page.
    fn page(&self, page: &Dictionary) -> Option<Vec<u8>> {
        let (_, contents) = self.doc.dereference(page.get(b"Contents").ok()?).ok()?;
        let pieces = match contents {
            Object::Array(all) => all.iter().collect(),
            one => vec![one],
        };
        let mut out = Vec::new();
        for piece in pieces {
            let (_, piece) = self.doc.dereference(piece).ok()?;
            out.extend(self.unpack(piece.as_stream().ok()?)?);
            out.push(b'\n');
        }
        Some(out)
    }

    fn dict(&self, from: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
        let (_, found) = self.doc.dereference(from.get(key).ok()?).ok()?;
        match found {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    fn stream(&self, id: ObjectId) -> Option<&'a Stream> {
        self.doc.get_object(id).ok()?.as_stream().ok()
    }

    /// Drawings with orders, by the names a list gives them.
    fn names(&self, resources: &'a Dictionary) -> Names {
        let mut out = Names::new();
        for (name, value) in self.dict(resources, b"XObject").into_iter().flatten() {
            let Ok(id) = value.as_reference() else {
                continue;
            };
            let picture = self.stream(id).is_none_or(|s| {
                s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
            });
            if !picture {
                out.entry(name.clone()).or_default().push(id);
            }
        }
        out
    }

    /// Masks, patterns and letters made of drawings.
    fn beside(&self, resources: &'a Dictionary) -> Vec<ObjectId> {
        let mut out = Vec::new();
        for (_, state) in self.dict(resources, b"ExtGState").into_iter().flatten() {
            let Ok((_, Object::Dictionary(state))) = self.doc.dereference(state) else {
                continue;
            };
            let group = self.dict(state, b"SMask").and_then(|m| m.get(b"G").ok());
            out.extend(group.and_then(|g| g.as_reference().ok()));
        }
        for (_, pattern) in self.dict(resources, b"Pattern").into_iter().flatten() {
            out.extend(pattern.as_reference().ok());
        }
        for (_, font) in self.dict(resources, b"Font").into_iter().flatten() {
            let Ok((_, Object::Dictionary(font))) = self.doc.dereference(font) else {
                continue;
            };
            for (_, letter) in self.dict(font, b"CharProcs").into_iter().flatten() {
                out.extend(letter.as_reference().ok());
            }
        }
        out
    }

    /// How many drawings one drawing shows, and how deep.
    fn size(&mut self, id: ObjectId, deep: usize) -> Result<(u64, usize), Refusal> {
        if let Some(known) = self.sizes.get(&id) {
            return Ok(*known);
        }
        let Some(stream) = self.stream(id) else {
            return Ok((0, 0));
        };
        if deep > DEEPEST || !self.open.insert(id) {
            return Err(endless());
        }
        let resources = self.dict(&stream.dict, b"Resources");
        let size = self.orders(resources, &|look| look.unpack(stream), deep)?;
        self.open.remove(&id);
        self.sizes.insert(id, size);
        Ok(size)
    }

    fn orders(
        &mut self,
        resources: Option<&'a Dictionary>,
        orders: &dyn Fn(&Self) -> Option<Vec<u8>>,
        deep: usize,
    ) -> Result<(u64, usize), Refusal> {
        let deeper = deep.saturating_add(1);
        let names = match resources {
            Some(r) => self.names(r),
            None => self.everywhere.clone(),
        };
        let (mut size, mut below) = (1u64, 0usize);
        if !names.is_empty() {
            let orders = orders(self).unwrap_or_default();
            if self.left.get() == 0 {
                return Err(Refusal::too_much("orders to draw"));
            }
            for (name, times) in shown(&orders) {
                for id in names.get(&name).into_iter().flatten() {
                    let (one, depth) = self.size(*id, deeper)?;
                    below = below.max(depth);
                    size = size.saturating_add(one.saturating_mul(times));
                }
            }
        }
        for id in resources.map(|r| self.beside(r)).unwrap_or_default() {
            let (one, depth) = self.size(id, deeper)?;
            size = size.saturating_add(one);
            below = below.max(depth);
        }
        if size > MOST {
            return Err(Refusal::new(
                "bomb",
                "a page shows its drawings so many times that no program can draw it",
            ));
        }
        let depth = below.saturating_add(1);
        if depth > DEEPEST {
            return Err(endless());
        }
        Ok((size, depth))
    }
}

fn endless() -> Refusal {
    Refusal::new(
        "bomb",
        "a drawing on a page holds itself, or too many inside each other",
    )
}

fn is_form(s: &Stream) -> bool {
    s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
}

/// Looks at the drawings of a file: none holds itself, and none shows others
/// so many times that a program would never be done.
///
/// # Errors
/// If one does.
pub fn check(doc: &Document) -> Result<(), Refusal> {
    let mut look = Look {
        doc,
        everywhere: Names::new(),
        sizes: HashMap::new(),
        open: HashSet::new(),
        left: Cell::new(ALL),
    };
    let mut without = false;
    let mut everywhere = Names::new();
    for object in doc.objects.values() {
        let dict = match object {
            Object::Dictionary(d) => d,
            Object::Stream(s) => {
                without |= is_form(s) && !s.dict.has(b"Resources");
                &s.dict
            }
            _ => continue,
        };
        for list in [Some(dict), look.dict(dict, b"Resources")]
            .into_iter()
            .flatten()
        {
            for (name, ids) in look.names(list) {
                everywhere.entry(name).or_default().extend(ids);
            }
        }
    }
    if without {
        for ids in everywhere.values_mut() {
            ids.sort_unstable();
            ids.dedup();
        }
        look.everywhere = everywhere;
    }
    for (id, object) in &doc.objects {
        match object {
            Object::Stream(s) if s.dict.has(b"Resources") || is_form(s) => {
                look.size(*id, 0)?;
            }
            Object::Dictionary(d)
                if d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Page") =>
            {
                // inherited ones are found by their names
                let resources = look.dict(d, b"Resources");
                look.orders(resources, &|look| look.page(d), 0)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn remarks_go_and_words_stay() {
        let orders =
            b"q % Secret Anna\n(100 % (50 %) \\) %) Tj %x\r1 0 0 RG\nBI /W 1 ID %\xff EI %y\n";
        let left = b"q \n(100 % (50 %) \\) %) Tj \r1 0 0 RG\nBI /W 1 ID %\xff EI %y\n";
        assert_eq!(without_remarks(orders), left);
        assert_eq!(without_remarks(b"/BIG 1 Tf %a"), b"/BIG 1 Tf ");
    }

    #[test]
    fn photos_lose_what_the_camera_wrote() {
        let mut photo = vec![0xff, 0xd8];
        let mut add = |mark: u8, inside: &[u8]| {
            photo.extend([
                0xff,
                mark,
                0,
                u8::try_from(inside.len()).unwrap().saturating_add(2),
            ]);
            photo.extend_from_slice(inside);
        };
        add(0xe0, b"JFIF\0\x01\x02\0\0\x48\0\x48\x01\x01RGB");
        add(0xe1, b"Exif\0\0GPS");
        add(0xee, b"Adobe\0\x64\0\0\0\0\x01");
        add(0xfe, b"Secret Anna");
        add(0xda, b"\x01\x01\0\0\x3f\0");
        photo.extend(b"dots\xff\0\xff\xd0dots\xff\xd9GPS");
        let clean = jpeg(&photo).unwrap();
        assert!(clean.ends_with(b"dots\xff\0\xff\xd0dots\xff\xd9"));
        let has = |w: &[u8]| clean.windows(w.len()).any(|c| c == w);
        assert!(has(b"JFIF") && has(b"Adobe"));
        assert!(!has(b"GPS") && !has(b"Anna") && !has(b"RGB"));
        assert_eq!(jpeg(&clean).unwrap(), clean);
        assert!(jpeg(b"\xff\xd8\xff\xe1\xff").is_err());
        assert!(jpeg(b"GIF89a").is_err());
    }

    fn doc(levels: u32, times: usize, circle: bool, own: bool) -> Document {
        let mut doc = Document::with_version("1.7");
        let mut last = doc.add_object(Stream::new(
            dictionary! { "Subtype" => "Form", "Resources" => dictionary! {} },
            b"0 0 1 1 re f".to_vec(),
        ));
        let first = last;
        for n in 0..levels {
            let name = format!("F{n}");
            let orders = format!(
                "/F#{:02x}{} Do ",
                b'0'.saturating_add(u8::try_from(n / 10).unwrap()),
                n % 10
            )
            .repeat(times);
            let orders = if n < 10 {
                format!("/{name} Do ").repeat(times)
            } else {
                orders
            };
            let mut dict = dictionary! { "Subtype" => "Form" };
            let names = dictionary! { "XObject" => dictionary! { name => last } };
            if own {
                dict.set("Resources", names);
            } else {
                doc.add_object(names);
            }
            last = doc.add_object(Stream::new(dict, orders.into_bytes()));
        }
        if circle {
            let names = dictionary! { "XObject" => dictionary! { "Me" => last } };
            let me = Stream::new(
                dictionary! { "Subtype" => "Form", "Resources" => names },
                b"/Me Do".to_vec(),
            );
            doc.set_object(first, me);
        }
        doc.add_object(dictionary! {
            "Type" => "Page",
            "Resources" => dictionary! { "XObject" => dictionary! { "P" => last } },
        });
        doc
    }

    #[test]
    fn drawings_inside_drawings_end() {
        assert!(check(&doc(3, 10, false, true)).is_ok());
        assert_eq!(check(&doc(12, 10, false, true)).unwrap_err().code, "bomb");
        assert_eq!(
            check(&doc(12, 10, false, false)).map_err(|e| e.code),
            Err("bomb")
        );
        assert_eq!(check(&doc(2, 1, true, true)).unwrap_err().code, "bomb");
        assert_eq!(check(&doc(60, 1, false, true)).unwrap_err().code, "bomb");
    }
}
