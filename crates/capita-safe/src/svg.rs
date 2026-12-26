// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Drawings (SVG): shapes, letters, colours. A drawing may hold programs,
//! load pages of strangers and grow without end; here only what is known to
//! be harmless stays, and it may lead only to itself (`#name`).

use crate::xml::{local, rewrite, text, walk, without_types, Fate, Part, Tag};
use crate::{quoted, Refusal};
use std::collections::{BTreeSet, HashMap};

/// The name of SVG.
pub const NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";
/// Most shapes once every reference is followed.
const SHAPES: u64 = 2_000_000;

/// Elements that only draw.
const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textPath",
    "defs",
    "use",
    "symbol",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "marker",
    "title",
    "desc",
    "style",
    "image",
    "switch",
    "filter",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
];

/// Elements that only say something about the program that drew it.
const SILENT: &[&str] = &["metadata", "namedview", "view", "cursor"];

/// Words before a bracket that calculate, colour or place, but never load.
/// Most rules of a style that lead to shapes.
const RULES: usize = 2_000;
/// Most signs in the name of a shape.
const LONGEST_NAME: usize = 300;
/// Most looks whether a rule concerns an element.
const LOOKS: usize = 5_000_000;

const FUNCTIONS: &[&str] = &[
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "matrix",
    "translate",
    "translatex",
    "translatey",
    "rotate",
    "scale",
    "scalex",
    "scaley",
    "skewx",
    "skewy",
    "calc",
    "blur",
    "drop-shadow",
    "opacity",
    "url",
    "not",
    "nth-child",
    "polygon",
    "circle",
    "inset",
    "ellipse",
];

/// `true` if a value or a style can reach nothing but the drawing itself.
fn stays_inside(value: &str) -> bool {
    // a backslash or a comment could hide a word from this look
    if value.contains(['\\', '@', '<']) || value.contains("/*") {
        return false;
    }
    let small = value.to_lowercase();
    if [
        "javascript:",
        "vbscript:",
        "behavior",
        "-moz-binding",
        "expression",
    ]
    .iter()
    .any(|w| small.contains(w))
    {
        return false;
    }
    let mut rest = small.as_str();
    while let Some((before, after)) = rest.split_once('(') {
        let word = before
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
            .next()
            .unwrap_or_default();
        if !word.is_empty() && !FUNCTIONS.contains(&word) {
            return false;
        }
        if word == "url" {
            let target = after.trim_start().trim_start_matches(['"', '\'']);
            if !target.starts_with('#') {
                return false;
            }
        }
        rest = after;
    }
    true
}

/// A drawing written anew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawing {
    /// The drawing.
    pub bytes: Vec<u8>,
    /// Names of elements and attributes that are gone and may be missed.
    pub left_out: BTreeSet<String>,
    /// Width and height as written, with their units.
    pub size: (Option<String>, Option<String>),
    /// Left, top, width and height of what is shown, as written.
    pub view: Option<String>,
    /// Shapes in it.
    pub shapes: u64,
    /// Letters that need a font on the reader's computer.
    pub letters: bool,
}

/// Draws a picture inside a drawing anew.
pub type Redraw<'a> = &'a mut dyn FnMut(&[u8]) -> Result<Vec<u8>, Refusal>;

/// Writes a drawing anew. `picture` draws a picture inside it anew.
///
/// # Errors
/// No drawing; one that grows without end; styles that load something; what
/// `picture` says.
pub fn clean(bytes: &[u8], picture: Redraw<'_>) -> Result<Drawing, Refusal> {
    let whole = without_types(text(bytes)?)?;
    let whole = whole.as_bytes();
    styles(whole)?;
    let mut out = Drawing {
        bytes: Vec::new(),
        left_out: BTreeSet::new(),
        size: (None, None),
        view: None,
        shapes: 0,
        letters: false,
    };
    // prefixes that mean SVG, and those that mean something else
    let mut prefixes: HashMap<String, bool> = HashMap::new();
    let mut root = true;
    out.bytes = rewrite(whole, &mut |tag| {
        for (name, value) in &tag.attributes {
            if let Some(prefix) = name.strip_prefix("xmlns:") {
                prefixes.insert(prefix.to_owned(), value == NAMESPACE);
            }
        }
        if let Some((prefix, _)) = tag.name.split_once(':') {
            if prefixes.get(prefix) != Some(&true) {
                return Ok(Fate::Drop);
            }
            tag.name = tag.local().to_owned();
        }
        if root && tag.name != "svg" {
            return Err(Refusal::damaged("no drawing in it"));
        }
        if tag.name == "a" {
            out.left_out.insert("a".into());
            return Ok(Fate::Unwrap);
        }
        if !ELEMENTS.contains(&tag.name.as_str()) {
            if !SILENT.contains(&tag.name.as_str()) {
                out.left_out.insert(quoted(&tag.name));
            }
            return Ok(Fate::Drop);
        }
        if tag.name == "image" && !inner_picture(tag, picture)? {
            out.left_out.insert("image".into());
            return Ok(Fate::Drop);
        }
        attributes(tag, &mut out.left_out);
        match tag.name.as_str() {
            "svg" if root => {
                out.size = (
                    tag.get("width").map(str::to_owned),
                    tag.get("height").map(str::to_owned),
                );
                out.view = tag.get("viewBox").map(str::to_owned);
                let names = [("xmlns", NAMESPACE), ("xmlns:xlink", XLINK)];
                tag.attributes
                    .splice(0..0, names.map(|(n, v)| (n.to_owned(), v.to_owned())));
            }
            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "use"
            | "image" => out.shapes = out.shapes.saturating_add(1),
            "text" => out.letters = true,
            _ => {}
        }
        root = false;
        Ok(Fate::Keep)
    })?;
    grows(&out.bytes)?;
    Ok(out)
}

/// Looks at a finished drawing: it is, sign for sign, what [`clean`] writes.
/// What a browser would read in another way than this program cannot stand
/// in it then.
///
/// # Errors
/// What would have to go.
pub fn check(
    bytes: &[u8],
    picture: &mut dyn FnMut(&[u8]) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let found = clean(bytes, &mut |p| picture(p).map(|()| p.to_vec()))?;
    if found.bytes == bytes {
        return Ok(());
    }
    let names: Vec<String> = found.left_out.into_iter().take(5).collect();
    Err(Refusal::new(
        "drawing",
        if names.is_empty() {
            "the drawing is not written the way finished ones are; make it ready first".into()
        } else {
            format!("the drawing holds more than shapes: {}", names.join(", "))
        },
    ))
}

/// Styles stand as letters between tags; they stay whole or not at all.
fn styles(bytes: &[u8]) -> Result<(), Refusal> {
    let mut path: Vec<bool> = Vec::new();
    let mut style = String::new();
    walk(bytes, &mut |part| {
        match part {
            Part::Open(tag) => {
                // a style is letters alone: something between them could
                // hide them from this look
                if path.last() == Some(&true) {
                    return Err(bad_style());
                }
                path.push(tag.local().eq_ignore_ascii_case("style"));
            }
            Part::Text(t) if path.last() == Some(&true) => style.push_str(t),
            Part::Text(_) => {}
            Part::Close => {
                if path.pop() == Some(true) {
                    let style = std::mem::take(&mut style);
                    let style = style.replace("<!--", "").replace("-->", "");
                    if !stays_inside(&style) {
                        return Err(bad_style());
                    }
                }
            }
        }
        Ok(())
    })
}

fn bad_style() -> Refusal {
    Refusal::new(
        "style",
        "the style of the drawing loads something or holds more than colours and lines; save it as plain SVG",
    )
}

fn attributes(tag: &mut Tag, left_out: &mut BTreeSet<String>) {
    let mut seen = BTreeSet::new();
    tag.attributes.retain_mut(|(name, value)| {
        let bare = local(name).to_owned();
        let small = bare.to_lowercase();
        match name.split_once(':').map(|(p, _)| p) {
            None if name == "xmlns" => return false,
            None => {}
            Some("xml") if matches!(bare.as_str(), "space" | "lang") => {}
            // prefixes are free, this one is always the same in what is written
            Some(_) if bare == "href" => *name = "xlink:href".into(),
            Some(_) => return false,
        }
        if small.starts_with("data-") || !seen.insert(name.clone()) {
            return false;
        }
        let good = if small.starts_with("on") {
            false
        } else if small == "href" {
            value.starts_with('#') || (tag.name == "image" && value.starts_with("data:image/"))
        } else {
            matches!(small.as_str(), "id" | "class" | "d" | "points")
                || small.starts_with("aria-")
                || stays_inside(value)
        };
        if !good {
            left_out.insert(quoted(&bare));
        }
        good
    });
}

/// Draws the picture in `image` anew; `false` if it lies elsewhere.
fn inner_picture(tag: &mut Tag, picture: Redraw<'_>) -> Result<bool, Refusal> {
    let mut found = false;
    for (name, value) in &mut tag.attributes {
        if local(name) != "href" {
            continue;
        }
        let Some((_, data)) = value
            .strip_prefix("data:image/")
            .and_then(|v| v.split_once(";base64,"))
        else {
            return Ok(false);
        };
        let new = picture(&from_base64(data)?)?;
        let kind = if new.starts_with(b"\x89PNG") {
            "png"
        } else if new.starts_with(b"\xff\xd8") {
            "jpeg"
        } else {
            return Ok(false);
        };
        *value = format!("data:image/{kind};base64,{}", to_base64(&new));
        found = true;
    }
    Ok(found)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes written with 64 signs.
///
/// # Errors
/// Other signs.
pub fn from_base64(text: &str) -> Result<Vec<u8>, Refusal> {
    let mut out = Vec::with_capacity(text.len());
    let (mut held, mut bits) = (0u32, 0u32);
    for b in text.bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        let n = BASE64
            .iter()
            .position(|c| *c == b)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| Refusal::damaged("a picture in it cannot be read"))?;
        held = (held << 6 | n) & 0xff_ffff;
        bits = bits.saturating_add(6);
        if bits >= 8 {
            bits = bits.saturating_sub(8);
            out.push((held >> bits & 0xff).to_le_bytes()[0]);
        }
    }
    Ok(out)
}

/// Writes bytes with 64 signs.
#[must_use]
pub fn to_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for three in bytes.chunks(3) {
        let at = |n: usize| three.get(n).copied().map_or(0, u32::from);
        let all = at(0) << 16 | at(1) << 8 | at(2);
        for (n, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            let sign = usize::try_from(all >> shift & 63)
                .ok()
                .and_then(|i| BASE64.get(i));
            match sign {
                Some(s) if n <= three.len() => out.push(char::from(*s)),
                _ => out.push('='),
            }
        }
    }
    out
}

struct Node {
    /// What it takes to draw it once.
    size: u64,
    children: Vec<usize>,
    refs: Vec<String>,
}

/// A name as browsers look for it: empty signs gone, `%61` as `a`.
fn names(after: &str) -> Vec<String> {
    let raw: String = after.chars().filter(|c| !c.is_control()).collect();
    let raw = raw.trim().to_owned();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        let sign = more
            .get(..2)
            .filter(|_| *first == b'%')
            .and_then(|two| std::str::from_utf8(two).ok())
            .and_then(|two| u8::from_str_radix(two, 16).ok());
        bytes.push(sign.unwrap_or(*first));
        rest = more.get(sign.map_or(0, |_| 2)..).unwrap_or_default();
    }
    let read = String::from_utf8_lossy(&bytes).into_owned();
    if raw == read {
        vec![raw]
    } else {
        vec![raw, read]
    }
}

/// `#names` a value leads to.
fn targets(value: &str, href: bool) -> Result<Vec<String>, Refusal> {
    if href {
        let after = value.trim_start().strip_prefix('#');
        return Ok(after.into_iter().flat_map(names).collect());
    }
    let small = value.to_ascii_lowercase();
    let mut out = Vec::new();
    for (at, word) in small.match_indices("url(") {
        let after = value.get(at.saturating_add(word.len())..);
        let after = after.unwrap_or_default().trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
        let after = after.trim_start_matches(['"', '\'']);
        let Some(name) = after.trim_start().strip_prefix('#') else {
            continue;
        };
        // nobody gives a shape a longer name, and whoever leaves out the
        // end hides where it leads to
        let end = quote.unwrap_or(')');
        let long = name.chars().take(LONGEST_NAME).take_while(|c| *c != end);
        let long: usize = long.map(char::len_utf8).sum();
        match name.get(long..).and_then(|rest| rest.chars().next()) {
            Some(next) if next == end => out.extend(names(name.get(..long).unwrap_or_default())),
            _ => return Err(Refusal::damaged("an address in the drawing without an end")),
        }
    }
    Ok(out)
}

/// A rule of a style sheet that leads to shapes: whom it concerns, where to.
struct Rule {
    /// Each: classes, names and elements that all have to fit.
    whom: Vec<Vec<String>>,
    to: Vec<String>,
}

impl Rule {
    fn fits(&self, tag: &Tag) -> bool {
        let classes: Vec<&str> = tag
            .get("class")
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        self.whom.iter().any(|all| {
            all.iter().all(|one| match one.split_at_checked(1) {
                Some((".", class)) => classes.contains(&class),
                Some(("#", id)) => tag.get("id") == Some(id),
                _ => tag.name.eq_ignore_ascii_case(one),
            })
        })
    }
}

/// The rules of a style sheet that lead to shapes. What this look does not
/// understand of a selector it leaves away: then it fits more than it would.
fn rules(sheet: &str) -> Result<Vec<Rule>, Refusal> {
    let mut out = Vec::new();
    let mut rest = sheet;
    while let Some((whom, after)) = rest.split_once('{') {
        // a rule without an end goes on to the end of the sheet
        let (what, after) = after.split_once('}').unwrap_or((after, ""));
        if what.contains('{') {
            return Err(bad_style());
        }
        rest = after;
        let to = targets(what, false)?;
        if to.is_empty() {
            continue;
        }
        if out.len() >= RULES {
            return Err(Refusal::too_much("rules in a style"));
        }
        // what stands in brackets narrows further
        let (mut deep, mut bare) = (0u32, String::new());
        for c in whom.chars() {
            match c {
                '(' | '[' => deep = deep.saturating_add(1),
                ')' | ']' => deep = deep.saturating_sub(1),
                c if deep == 0 => bare.push(c),
                _ => {}
            }
        }
        let whom = bare.split(',').map(one_selector).collect();
        out.push(Rule { whom, to });
    }
    Ok(out)
}

/// `g.a > path.b:hover` as `path`, `.b`.
fn one_selector(selector: &str) -> Vec<String> {
    let last = selector
        .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
        .rfind(|s| !s.is_empty())
        .unwrap_or_default();
    let mut parts: Vec<String> = vec![String::new()];
    for c in last.chars() {
        if matches!(c, '.' | '#' | ':') {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push(c);
        }
    }
    parts.retain(|p| !p.is_empty() && !p.starts_with(':') && p != "*");
    parts
}

/// A shape may be shown many times by its name, inside others that are shown
/// many times: ten names are enough for more shapes than atoms.
/// Answers how many shapes there are once every reference is followed.
///
/// # Errors
/// It cannot be read, a shape holds itself, or there are too many.
pub fn grows(bytes: &[u8]) -> Result<u64, Refusal> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut path: Vec<usize> = Vec::new();
    let mut sheet = String::new();
    let mut in_style = false;
    walk(bytes, &mut |part| {
        match part {
            Part::Open(tag) => in_style = tag.name == "style",
            Part::Text(t) if in_style => sheet.push_str(t),
            Part::Text(_) => {}
            Part::Close => in_style = false,
        }
        Ok(())
    })?;
    let rules = rules(&sheet)?;
    let mut looks = 0usize;
    walk(bytes, &mut |part| {
        match part {
            Part::Open(tag) => {
                looks = looks.saturating_add(rules.iter().map(|r| r.whom.len()).sum());
                if looks > LOOKS {
                    return Err(Refusal::too_much("rules in a style"));
                }
                let me = nodes.len();
                if let Some(parent) = path.last().and_then(|p| nodes.get_mut(*p)) {
                    parent.children.push(me);
                }
                let mut refs = Vec::new();
                for (n, v) in &tag.attributes {
                    refs.extend(targets(v, local(n) == "href")?);
                }
                let fitting = rules.iter().filter(|r| r.fits(tag));
                refs.extend(fitting.flat_map(|r| r.to.iter().cloned()));
                if let Some(id) = tag.get("id") {
                    names.entry(id.to_owned()).or_insert(me);
                }
                let long = |(n, v): &(String, String)| {
                    matches!(local(n), "d" | "points").then_some(v.len() / 64)
                };
                let long: usize = tag.attributes.iter().filter_map(long).sum();
                nodes.push(Node {
                    size: u64::try_from(long).unwrap_or(u64::MAX).saturating_add(1),
                    children: Vec::new(),
                    refs,
                });
                path.push(me);
            }
            Part::Close => {
                path.pop();
            }
            Part::Text(_) => {}
        }
        Ok(())
    })?;
    // sizes from the leaves on, without calling itself: a stack of its own
    let mut sizes: Vec<Option<u64>> = vec![None; nodes.len()];
    let mut open: BTreeSet<usize> = BTreeSet::new();
    let mut stack = vec![0usize];
    while let Some(&me) = stack.last() {
        let Some(node) = nodes.get(me) else { break };
        if sizes.get(me).copied().flatten().is_some() {
            stack.pop();
            continue;
        }
        let first = open.insert(me);
        let refs = node.refs.iter().filter_map(|r| names.get(r));
        let mut size = node.size;
        let mut wait = false;
        for next in node.children.iter().chain(refs) {
            match sizes.get(*next).copied().flatten() {
                Some(n) => size = size.saturating_add(n),
                None if open.contains(next) => {
                    return Err(Refusal::damaged("a shape of the drawing that holds itself"))
                }
                None if first => {
                    stack.push(*next);
                    wait = true;
                }
                None => return Err(Refusal::damaged("a shape of the drawing that holds itself")),
            }
        }
        if size > SHAPES {
            return Err(Refusal::new(
                "bomb",
                "the drawing shows its shapes so many times that no program can draw it",
            ));
        }
        if !wait {
            open.remove(&me);
            if let Some(s) = sizes.get_mut(me) {
                *s = Some(size);
            }
            stack.pop();
        }
    }
    Ok(sizes.first().copied().flatten().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn cleaned(inside: &str) -> Result<Drawing, Refusal> {
        let all = format!(
            "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/x.dtd\"><svg xmlns='{NAMESPACE}' xmlns:xlink='{XLINK}' xmlns:ink='http://ink' xmlns:s='{NAMESPACE}' width='10mm'>{inside}</svg>"
        );
        clean(all.as_bytes(), &mut |p| Ok(p.to_vec()))
    }

    fn inside(text: &str) -> String {
        let d = cleaned(text).unwrap();
        let all = String::from_utf8(d.bytes.clone()).unwrap();
        // what is finished passes, and stays as it is
        check(&d.bytes, &mut |_| Ok(())).unwrap();
        let at = all.find("width=\"10mm\"").unwrap();
        let rest = all.get(at..).unwrap();
        rest.split_once('>')
            .unwrap()
            .1
            .trim_end_matches("</svg>")
            .to_owned()
    }

    #[test]
    fn only_shapes_stay() {
        assert_eq!(
            inside("<script>x</script><foreignObject><p/></foreignObject><s:rect id='a' onclick='x' ink:y='1' width='1'/><a xlink:href='http://x'><path d='M0 0'/></a><ink:z/><animate/>"),
            "<rect id=\"a\" width=\"1\"/><path d=\"M0 0\"/>"
        );
        assert_eq!(
            inside("<use xlink:href='#a'/><use href='http://x#a'/><rect fill='url(http://x)' stroke='url(#a)' style='fill:image-set(\"http://x\")'/>"),
            "<use xlink:href=\"#a\"/><use/><rect stroke=\"url(#a)\"/>"
        );
        // a prefix that means nothing here
        assert_eq!(inside("<q:rect/>"), "");
        assert_eq!(inside("<image href='http://x/a.png'/>"), "");
        let png = to_base64(b"\x89PNG");
        assert!(
            inside(&format!("<image href='data:image/x;base64,{png}'/>")).contains("image/png")
        );
    }

    #[test]
    fn styles_that_load_are_refused() {
        assert!(inside("<style>.a{fill:rgb(1,2,3);mask:url(#m)}</style>").contains("rgb"));
        for bad in [
            "@import 'http://x'",
            ".a{fill:url(http://x)}",
            ".a{fill:u\\72l(x)}",
            ".a{fill:url/**/(x)}",
            ".a{background:image-set('x')}",
        ] {
            let no = cleaned(&format!("<style>{bad}</style>")).unwrap_err();
            assert_eq!(no.code, "style", "{bad}");
        }
    }

    #[test]
    fn nothing_hides_in_a_style() {
        for bad in [
            "@import url(http://x)<title/>",
            "rect{fill:url(http://x)}<style>a{}</style>",
        ] {
            let no = cleaned(&format!("<style>{bad}</style>")).unwrap_err();
            assert_eq!(no.code, "style", "{bad}");
        }
    }

    /// Forty times twice the one before, by every way to a name.
    #[test]
    fn what_grows_by_other_ways_is_refused() {
        let grown = |one: &dyn Fn(u32) -> String, style: &str| {
            let mut all = format!("{style}<pattern id='a0'><rect/></pattern>");
            for n in 1..40 {
                all.push_str(&format!("<pattern id='a{n}'>{0}{0}</pattern>", one(n)));
            }
            cleaned(&all).map_err(|e| e.code)
        };
        let before = |n: u32| n.saturating_sub(1);
        for one in [
            (&|n| format!("<use href='#%61{}'/>", before(n))) as &dyn Fn(u32) -> String,
            &|n| format!("<use href='#a{}&#10; '/>", before(n)),
            &|n| format!("<rect fill='URL(#a{})'/>", before(n)),
            &|n| format!("<rect fill='url( \"#%61{}\")'/>", before(n)),
        ] {
            assert_eq!(grown(one, "").unwrap_err(), "bomb", "{}", one(1));
        }
        let open = grown(&|n| format!("<rect fill='url(#a{}'/>", before(n)), "");
        assert_eq!(open.unwrap_err(), "damaged");
        let sheet = |whom: &dyn Fn(u32) -> String| {
            let all: String = (1..40)
                .map(|n| format!("{}{{fill:Url(#a{})}}", whom(n), before(n)))
                .collect();
            format!("<style>{all}</style>")
        };
        let class = |n| format!("<rect class='x c{n}' id='i{n}'/>");
        for whom in [
            (&|n| format!(".c{n}")) as &dyn Fn(u32) -> String,
            &|n| format!("b, svg > rect.c{n}:not(.q)"),
            &|n| format!("#i{n}"),
        ] {
            assert_eq!(
                grown(&class, &sheet(whom)).unwrap_err(),
                "bomb",
                "{}",
                whom(1)
            );
        }
        assert_eq!(
            cleaned("<style>.a{.b{fill:url(#c)}}</style>")
                .unwrap_err()
                .code,
            "style"
        );
        // as drawing programs write it
        assert!(cleaned("<style>.c1{fill:url(#g)}.c2{clip-path:url(#k)}</style><clipPath id='k'><rect class='c1'/></clipPath><g class='c2'><path class='c1'/></g>").is_ok());
    }

    #[test]
    fn what_grows_is_refused() {
        let mut all = String::from("<g id='l0'><rect/><rect/></g>");
        for n in 1..40 {
            let one = format!("<use href='#l{}'/>", n - 1);
            all.push_str(&format!("<g id='l{n}'>{one}{one}</g>"));
        }
        assert_eq!(cleaned(&all).unwrap_err().code, "bomb");
        assert_eq!(
            cleaned("<g id='a'><use href='#a'/></g>").unwrap_err().code,
            "damaged"
        );
        let two = "<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/></g>";
        assert_eq!(cleaned(two).unwrap_err().code, "damaged");
        // the same shape twice is no circle
        assert!(cleaned("<path id='a'/><use href='#a'/><use href='#a'/>").is_ok());
    }

    #[test]
    fn sixty_four_signs() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"\xff\0\xfe\x01"] {
            assert_eq!(from_base64(&to_base64(bytes)).unwrap(), bytes);
        }
        assert_eq!(to_base64(b"ab"), "YWI=");
        assert!(from_base64("*").is_err());
    }
}
