// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Letters and tables: DOCX, XLSX (Word, Excel) and ODT, ODS (LibreOffice),
//! also their templates.
//!
//! What an office program could do because a file says so: run small
//! programs (macros, controls), start other programs (DDE, OLE), load or
//! send something while the file opens (pictures, templates, tables and
//! data from outside). A list of what is allowed, not of what is forbidden:
//! a piece nobody here knows is refused. Links that wait for a click stay,
//! to the web and to a mail address only.

use crate::formula::{self, By};
use crate::xml::{local, walk, Part, Tag};
use crate::zipped::{Limits, Piece};
use crate::{quoted, Refusal};
use std::collections::{BTreeSet, HashMap};

/// What the file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A letter of Word.
    Docx,
    /// A template for letters of Word.
    Dotx,
    /// A table of Excel.
    Xlsx,
    /// A template for tables of Excel.
    Xltx,
    /// A letter of LibreOffice.
    Odt,
    /// A template for letters of LibreOffice.
    Ott,
    /// A table of LibreOffice.
    Ods,
    /// A template for tables of LibreOffice.
    Ots,
}

const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
const EXCEL: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.";
const OPEN: &str = "application/vnd.oasis.opendocument.";

impl Kind {
    /// The ending of its name.
    #[must_use]
    pub const fn ending(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Dotx => "dotx",
            Self::Xlsx => "xlsx",
            Self::Xltx => "xltx",
            Self::Odt => "odt",
            Self::Ott => "ott",
            Self::Ods => "ods",
            Self::Ots => "ots",
        }
    }

    /// Its name on the web.
    #[must_use]
    pub fn mime(self) -> String {
        match self {
            Self::Docx => format!("{WORD}document"),
            Self::Dotx => format!("{WORD}template"),
            Self::Xlsx => format!("{EXCEL}sheet"),
            Self::Xltx => format!("{EXCEL}template"),
            Self::Odt => format!("{OPEN}text"),
            Self::Ott => format!("{OPEN}text-template"),
            Self::Ods => format!("{OPEN}spreadsheet"),
            Self::Ots => format!("{OPEN}spreadsheet-template"),
        }
    }

    /// `true` for the kinds of LibreOffice.
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Odt | Self::Ott | Self::Ods | Self::Ots)
    }

    const ALL: [Self; 8] = [
        Self::Docx,
        Self::Dotx,
        Self::Xlsx,
        Self::Xltx,
        Self::Odt,
        Self::Ott,
        Self::Ods,
        Self::Ots,
    ];
}

/// What was found in a good file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Office {
    /// What it is.
    pub kind: Kind,
    /// Hosts its links lead to.
    pub hosts: BTreeSet<String>,
    /// Notes in the margin, written by people whose names are in them.
    pub comments: usize,
    /// Changes that are neither accepted nor rejected.
    pub changes: usize,
}

/// Limits of an office file.
pub const LIMITS: Limits = Limits {
    pieces: 3_000,
    piece: 128 * 1024 * 1024,
    all: 512 * 1024 * 1024,
};

fn macros() -> Refusal {
    Refusal::new(
        "macros",
        "the file carries macros (small programs); save it without them, for example as DOCX, XLSX, ODT or ODS",
    )
}

pub(crate) fn outside(what: &str) -> Refusal {
    Refusal::new(
        "outside",
        format!(
            "the file loads something from outside when it is opened: {}",
            quoted(what)
        ),
    )
}

fn unknown(what: &str) -> Refusal {
    Refusal::new(
        "unknown-part",
        format!(
            "the file holds something that has no place in a letter or a table: {}",
            quoted(what)
        ),
    )
}

pub(crate) fn starts(what: &str) -> Refusal {
    Refusal::new(
        "starts-programs",
        format!(
            "something in the file can start another program: {}",
            quoted(what)
        ),
    )
}

fn piece<'a>(pieces: &'a [Piece], name: &str) -> Option<&'a Piece> {
    pieces.iter().find(|p| p.name == name)
}

/// Endings of pieces that are looked at as XML.
fn is_xml(ending: &str) -> bool {
    ["xml", "rels", "vml"]
        .iter()
        .any(|e| ending.eq_ignore_ascii_case(e))
}

/// What an archive is, by what it says of itself; `None` if it is no letter
/// and no table.
///
/// # Errors
/// A file that says it carries macros, or a list of its pieces that cannot
/// be read.
pub fn kind(pieces: &[Piece]) -> Result<Option<Kind>, Refusal> {
    if let Some(mime) = piece(pieces, "mimetype") {
        if pieces
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case("[Content_Types].xml"))
        {
            return Err(Refusal::new(
                "two-faced",
                "the file is two files in one: for one program a letter, for another something else",
            ));
        }
        let mime = String::from_utf8_lossy(&mime.bytes);
        let mime = mime.trim();
        return Ok(Kind::ALL
            .into_iter()
            .filter(|k| k.is_open())
            .find(|k| k.mime() == mime));
    }
    let Some(types) = piece(pieces, "[Content_Types].xml") else {
        return Ok(None);
    };
    let mut found = None;
    let mut programs = false;
    let mut lies: Option<String> = None;
    walk(&types.bytes, &mut |part| {
        let Part::Open(tag) = part else { return Ok(()) };
        let said = tag.only("ContentType")?.unwrap_or_default();
        let small = said.to_ascii_lowercase();
        // what is read as XML must be called so: else nobody here looks at it
        let named = match tag.only("PartName")? {
            Some(name) => name.rsplit('.').next(),
            None => tag.only("Extension")?,
        };
        if small.ends_with("xml") && !named.is_some_and(is_xml) {
            lies.get_or_insert_with(|| said.to_owned());
        }
        programs |= ["macro", "vba", "activex"]
            .iter()
            .any(|w| small.contains(w));
        let whole = said.strip_suffix(".main+xml");
        if let Some(kind) = whole.and_then(|w| Kind::ALL.into_iter().find(|k| k.mime() == w)) {
            found = Some(kind);
        }
        Ok(())
    })?;
    if programs {
        return Err(macros());
    }
    if let (Some(_), Some(said)) = (found, lies) {
        return Err(unknown(&said));
    }
    Ok(found)
}

/// Where a link may lead that somebody has to click: the web, a mail
/// address, a place in the file itself.
pub(crate) fn link(to: &str, hosts: &mut BTreeSet<String>) -> Result<(), Refusal> {
    let to = to.trim();
    if to.is_empty() || to.starts_with('#') {
        return Ok(());
    }
    let small = to.to_ascii_lowercase();
    if small.starts_with("mailto:") {
        return Ok(());
    }
    let rest = small
        .strip_prefix("https://")
        .or_else(|| small.strip_prefix("http://"))
        .ok_or_else(|| {
            Refusal::new(
                "odd-link",
                format!(
                    "a link leads neither to a web page nor to a mail address: {}",
                    quoted(to)
                ),
            )
        })?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    hosts.insert(quoted(host));
    Ok(())
}

/// `true` if the name leads to another piece of the same file.
fn inside(to: &str) -> bool {
    !to.contains([':', '\\']) && !to.starts_with("//") && !to.contains('\0')
}

/// Fields of Word that only show what is in the file or whose computer it
/// is, or ask the reader; and those of lists of contents.
const FIELDS: &str = "
ADDRESSBLOCK ADVANCE ASK AUTHOR AUTONUM AUTONUMLGL AUTONUMOUT AUTOTEXT AUTOTEXTLIST BARCODE
BIBLIOGRAPHY CITATION COMMENTS COMPARE CREATEDATE DATE DISPLAYBARCODE DOCPROPERTY DOCVARIABLE EDITTIME EQ
FILENAME FILESIZE FILLIN FORMCHECKBOX FORMDROPDOWN FORMTEXT GOTOBUTTON GREETINGLINE HYPERLINK IF INDEX
INFO KEYWORDS LASTSAVEDBY LISTNUM MERGEBARCODE MERGEFIELD MERGEREC MERGESEQ NEXT NEXTIF NOTEREF NUMCHARS
NUMPAGES NUMWORDS PAGE PAGEREF PRINTDATE QUOTE REF REVNUM SAVEDATE SECTION SECTIONPAGES SEQ SET SHAPE
SKIPIF STYLEREF SUBJECT SYMBOL TEMPLATE TIME TITLE USERADDRESS USERINITIALS USERNAME
TA TC TOA TOC XE";

/// What a HYPERLINK field leads to: all its words that do not belong to a
/// switch. `HYPERLINK "address" \l "place" \o "words" \t "window"`
fn addresses(code: &str) -> Vec<String> {
    let is_quote = |c: char| matches!(c, '"' | '\u{201c}' | '\u{201d}' | '\u{201e}');
    let mut found = Vec::new();
    let mut signs = code.chars().peekable();
    let mut of_switch = false;
    while let Some(c) = signs.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '\\' && signs.peek() != Some(&'\\') {
            let switch = signs.next().unwrap_or(' ');
            of_switch = matches!(switch.to_ascii_lowercase(), 'l' | 'o' | 't');
            continue;
        }
        let mut word = String::new();
        let quoted = is_quote(c);
        if !quoted {
            word.push(c);
        }
        while let Some(next) = signs.next_if(|n| quoted || !(n.is_whitespace() || is_quote(*n))) {
            if quoted && is_quote(next) {
                break;
            }
            word.push(next);
        }
        if !std::mem::take(&mut of_switch) {
            found.push(word);
        }
    }
    found
}

fn field(code: &str, hosts: &mut BTreeSet<String>) -> Result<(), Refusal> {
    let code = code.trim();
    if code.is_empty() {
        return Ok(());
    }
    let name = code
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\\')
        .next()
        .unwrap_or_default()
        .to_uppercase();
    let shows = name.starts_with('=') || FIELDS.split_ascii_whitespace().any(|f| f == name);
    if !shows {
        return Err(match name.as_str() {
            "DDE" | "DDEAUTO" | "MACROBUTTON" | "EMBED" | "LINK" => starts(code),
            _ => outside(code),
        });
    }
    if name == "HYPERLINK" {
        for to in addresses(code.get(name.len()..).unwrap_or_default()) {
            link(&to, hosts)?;
        }
    } else if code.contains("://") || code.contains("\\\\") {
        return Err(outside(code));
    }
    Ok(())
}

/// The fields of one piece of a letter: their code stands in many small
/// pieces, and fields stand inside each other.
#[derive(Default)]
struct Fields {
    /// Codes of the fields open now; `None` once the result begins.
    open: Vec<Option<String>>,
    /// Code outside of a field: some programs take it all the same.
    stray: String,
}

impl Fields {
    fn say(&mut self, text: &str) {
        match self.open.iter_mut().rev().find_map(Option::as_mut) {
            Some(code) => code.push_str(text),
            None => self.stray.push_str(text),
        }
    }

    /// Letters of the page: part of the code while a field waits for it.
    fn show(&mut self, text: &str) {
        if let Some(Some(code)) = self.open.last_mut() {
            code.push_str(text);
        }
    }

    fn mark(&mut self, how: &str, hosts: &mut BTreeSet<String>) -> Result<(), Refusal> {
        match how {
            "begin" => {
                // a name put together by another field cannot be judged
                if let Some(Some(code)) = self.open.last_mut() {
                    if code.trim().is_empty() || !code.contains(|c: char| c.is_whitespace()) {
                        return Err(outside("a field inside the name of a field"));
                    }
                    code.push(' ');
                }
                self.open.push(Some(String::new()));
            }
            "separate" => {
                if let Some(code) = self.open.last_mut().and_then(Option::take) {
                    field(&code, hosts)?;
                }
            }
            "end" => {
                if let Some(Some(code)) = self.open.pop() {
                    field(&code, hosts)?;
                }
            }
            _ => return Err(unknown("a field")),
        }
        Ok(())
    }

    fn done(self, hosts: &mut BTreeSet<String>) -> Result<(), Refusal> {
        self.open
            .into_iter()
            .flatten()
            .chain([self.stray])
            .try_for_each(|code| field(&code, hosts))
    }
}

/// Relations between pieces that stand for things to read.
const RELATIONS: [&str; 40] = [
    "officeDocument",
    "calcChain",
    "chart",
    "chartColorStyle",
    "chartStyle",
    "chartUserShapes",
    "chartsheet",
    "chartEx",
    "comments",
    "commentsExtended",
    "commentsExtensible",
    "commentsIds",
    "core-properties",
    "custom-properties",
    "customXml",
    "customXmlProps",
    "diagramColors",
    "diagramData",
    "diagramDrawing",
    "diagramLayout",
    "diagramQuickStyle",
    "drawing",
    "endnotes",
    "extended-properties",
    "font",
    "fontTable",
    "footer",
    "footnotes",
    "glossaryDocument",
    "header",
    "hyperlink",
    "image",
    "numbering",
    "package",
    "people",
    "person",
    "settings",
    "sharedStrings",
    "sheetMetadata",
    "styles",
];
/// More of them, for tables and the look.
const MORE: [&str; 12] = [
    "pivotCacheDefinition",
    "pivotCacheRecords",
    "pivotTable",
    "rdRichValue",
    "slicer",
    "slicerCache",
    "stylesWithEffects",
    "table",
    "theme",
    "threadedComment",
    "timeline",
    "timelineCache",
];
/// And the rest.
const REST: [&str; 4] = ["themeOverride", "vmlDrawing", "webSettings", "worksheet"];

fn relation(tag: &Tag, hosts: &mut BTreeSet<String>) -> Result<(), Refusal> {
    let kind = tag.only("Type")?.unwrap_or_default();
    let name = kind.rsplit('/').next().unwrap_or_default();
    let to = tag.only("Target")?.unwrap_or_default();
    let small = name.to_ascii_lowercase();
    if small.contains("vba") || small.contains("macro") {
        return Err(macros());
    }
    if is_outward(tag)? {
        return if name == "hyperlink" {
            link(to, hosts)
        } else {
            Err(outside(to))
        };
    }
    if ["activex", "control", "oleobject", "ctrlprop"]
        .iter()
        .any(|w| small.contains(w))
    {
        return Err(starts(name));
    }
    if !(RELATIONS.contains(&name) || MORE.contains(&name) || REST.contains(&name)) {
        return Err(unknown(name));
    }
    if !inside(to) {
        return Err(outside(to));
    }
    // all but these are read as XML
    let other = matches!(name, "font" | "hyperlink" | "image" | "package");
    if other || to.rsplit('.').next().is_some_and(is_xml) {
        Ok(())
    } else {
        Err(unknown(to))
    }
}

/// `true` if a relation leads out of the file.
fn is_outward(tag: &Tag) -> Result<bool, Refusal> {
    Ok(tag.only("TargetMode")?.is_some_and(|m| m != "Internal"))
}

/// Names of the relations that lead out of the file, by the piece they
/// belong to, in small letters.
type Outward = HashMap<String, BTreeSet<String>>;

fn outward(pieces: &[Piece]) -> Result<Outward, Refusal> {
    let mut out = Outward::new();
    for p in pieces {
        let small = p.name.to_lowercase();
        let Some(of) = small.strip_suffix(".rels") else {
            continue;
        };
        let mut ids = BTreeSet::new();
        walk(&p.bytes, &mut |part| {
            if let Part::Open(tag) = part {
                if is_outward(tag)? {
                    ids.insert(tag.only("Id")?.unwrap_or_default().trim().to_owned());
                }
            }
            Ok(())
        })?;
        if !ids.is_empty() {
            out.insert(of.replacen("_rels/", "", 1), ids);
        }
    }
    Ok(out)
}

/// Elements that wait for a click before they lead out of the file.
const WAIT: [&str; 4] = ["hyperlink", "hlinkClick", "hlinkHover", "hlinkMouseOver"];

/// Old drawings that lead somewhere when somebody clicks them.
const CLICKED: [&str; 11] = [
    "arc",
    "curve",
    "group",
    "image",
    "line",
    "oval",
    "polyline",
    "rect",
    "roundrect",
    "shape",
    "shapetype",
];

/// Elements that do something when somebody clicks them.
const ACTS: [&str; 6] = [
    "docPr",
    "cNvPr",
    "shape",
    "rect",
    "hlinkClick",
    "hlinkHover",
];

/// Elements of Word and Excel that load, send or start something.
const FORBIDDEN: [&str; 24] = [
    "altchunk",
    "attachedtemplate",
    "connection",
    "control",
    "controls",
    "datasourceobject",
    "ddeitem",
    "ddelink",
    "externalreference",
    "externallink",
    "externalbook",
    "frameset",
    "mailmerge",
    "movie",
    "oleobject",
    "oleobjects",
    "olelink",
    "quicktimefile",
    "audiofile",
    "videofile",
    "savethroughxslt",
    "script",
    "webpublishitem",
    "webvideopr",
];

fn microsoft(piece: &Piece, outward: &Outward, out: &mut Office) -> Result<(), Refusal> {
    let small = piece.name.to_lowercase();
    let outward = outward.get(&small);
    if small.ends_with(".rels") {
        return walk(&piece.bytes, &mut |part| match part {
            Part::Open(tag) if tag.local() == "Relationship" => relation(tag, &mut out.hosts),
            _ => Ok(()),
        });
    }
    let mut fields = Fields::default();
    // elements open now whose letters matter
    let mut path: Vec<Listen> = Vec::new();
    let mut heard = String::new();
    walk(&piece.bytes, &mut |part| {
        match part {
            Part::Open(tag) => {
                let name = tag.local();
                let small = name.to_ascii_lowercase();
                // letters that matter stand alone: something between them
                // could hide them from this look
                if path.last().is_some_and(|l| *l != Listen::No) {
                    return Err(unknown(name));
                }
                if FORBIDDEN.contains(&small.as_str()) {
                    return Err(if small.contains("ole") || small.contains("control") {
                        starts(name)
                    } else {
                        outside(name)
                    });
                }
                let listen = match name {
                    "instrText" | "delInstrText" => Listen::Code,
                    "t" | "delText" => Listen::Words,
                    "f"
                    | "formula"
                    | "formula1"
                    | "formula2"
                    | "definedName"
                    | "calculatedColumnFormula"
                    | "totalsRowFormula" => Listen::Formula,
                    _ => Listen::No,
                };
                match name {
                    "comment" | "threadedComment" => {
                        out.comments = out.comments.saturating_add(1);
                    }
                    "ins" | "del" | "moveFrom" | "moveTo" | "cellIns" | "cellDel" | "cellMerge"
                    | "numberingChange" => {
                        out.changes = out.changes.saturating_add(1);
                    }
                    _ if name.ends_with("PrChange") => {
                        out.changes = out.changes.saturating_add(1);
                    }
                    "fldSimple" => {
                        field(tag.only("instr")?.unwrap_or_default(), &mut out.hosts)?;
                    }
                    "fldChar" => {
                        fields.mark(tag.only("fldCharType")?.unwrap_or_default(), &mut out.hosts)?
                    }
                    "definedName" => {
                        let name = tag.only("name")?.unwrap_or_default().to_ascii_lowercase();
                        if name.contains("auto_") || tag.get("macro").is_some() {
                            return Err(macros());
                        }
                    }
                    _ => {}
                }
                if let Some(ids) = outward.filter(|_| !WAIT.contains(&name)) {
                    if tag.plain().any(|(_, v)| ids.contains(v.trim())) {
                        return Err(outside(name));
                    }
                }
                for (key, value) in tag.plain() {
                    let key = key.to_ascii_lowercase();
                    match key.as_str() {
                        "href" if value.starts_with("rId") => {}
                        "href" if CLICKED.contains(&name) => link(value, &mut out.hosts)?,
                        "href" => return Err(outside(value)),
                        "src" | "background" | "source" if !inside(value) => {
                            return Err(outside(value))
                        }
                        "macro" if !value.trim().is_empty() => return Err(macros()),
                        // the one place where a script stands in a letter
                        "action" if !value.trim().is_empty() && ACTS.contains(&name) => {
                            return Err(starts(value));
                        }
                        // of a pivot table
                        "formula" => formula::check(value, By::Microsoft, &mut out.hosts)?,
                        k if k.starts_with("on") && value.contains('(') => {
                            return Err(macros());
                        }
                        _ => {}
                    }
                }
                path.push(listen);
            }
            Part::Text(text) => {
                if path.last().is_some_and(|l| *l != Listen::No) {
                    heard.push_str(text);
                }
            }
            Part::Close => match path.pop() {
                Some(Listen::Code) => fields.say(&std::mem::take(&mut heard)),
                Some(Listen::Formula) => {
                    let heard = std::mem::take(&mut heard);
                    formula::check(&heard, By::Microsoft, &mut out.hosts)?;
                }
                Some(Listen::Words) => fields.show(&std::mem::take(&mut heard)),
                _ => {}
            },
        }
        Ok(())
    })?;
    fields.done(&mut out.hosts)
}

/// What the letters inside an element are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listen {
    No,
    /// The code of a field.
    Code,
    /// A calculation.
    Formula,
    /// Letters of the page.
    Words,
}

/// Elements of LibreOffice that load, send or start something.
const CLOSED: [&str; 26] = [
    "applet",
    // forms that fetch and send (XForms)
    "bind",
    "cell-range-source",
    "connection-data-source",
    "connection-resource",
    "database-source-query",
    "database-source-sql",
    "database-source-table",
    "dde-connection",
    "dde-connection-decl",
    "dde-link",
    "dde-source",
    "encryption-data",
    "event-listener",
    "execute-macro",
    "filter-options",
    "floating-frame",
    "instance",
    "model",
    "object-ole",
    "param",
    "plugin",
    "script",
    "section-source",
    "submission",
    "table-source",
];

fn open_document(piece: &Piece, out: &mut Office) -> Result<(), Refusal> {
    walk(&piece.bytes, &mut |part| {
        let Part::Open(tag) = part else { return Ok(()) };
        let name = tag.local();
        if CLOSED.contains(&name) {
            return Err(
                if name.contains("event") || name.contains("macro") || name == "script" {
                    macros()
                } else if name == "encryption-data" {
                    Refusal::new(
                        "locked",
                        "the file is locked with a password; save it without one",
                    )
                } else if name.starts_with("dde") || name == "object-ole" {
                    starts(name)
                } else {
                    outside(name)
                },
            );
        }
        match name {
            "annotation" => out.comments = out.comments.saturating_add(1),
            // each change, of letters or of cells, says by whom
            "change-info" => out.changes = out.changes.saturating_add(1),
            _ => {}
        }
        if tag.attributes.iter().any(|(n, _)| n == "xml:base") {
            return Err(outside("xml:base"));
        }
        for (key, value) in tag.plain() {
            match key {
                "href" if name == "a" => link(value, &mut out.hosts)?,
                "href" | "image-data" | "src" | "schema" | "resource" | "action"
                    if !inside(value)
                        || value.trim_start().starts_with(['/', '.'])
                            && !value.trim_start().starts_with("./") =>
                {
                    return Err(outside(value));
                }
                "formula" => formula::check(value, By::Open, &mut out.hosts)?,
                "condition" | "expression" => {
                    formula::check(value, By::OpenCondition, &mut out.hosts)?;
                }
                "value" if name == "condition" => {
                    formula::check(value, By::OpenCondition, &mut out.hosts)?;
                }
                "macro-name" | "script-name" => return Err(macros()),
                _ => {}
            }
        }
        Ok(())
    })
}

/// Pictures an office file may hold, by their first bytes.
#[must_use]
pub fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
}

/// Looks at every piece of a letter or a table.
///
/// # Errors
/// Why it is not taken.
pub fn check(pieces: &[Piece]) -> Result<Office, Refusal> {
    check_at(pieces, 0)
}

fn check_at(pieces: &[Piece], depth: u8) -> Result<Office, Refusal> {
    // the names tell first: a file may lie about what it is
    for p in pieces {
        let small = p.name.to_lowercase();
        if ["vba", "macrosheet", "basic/", "scripts/", "dialogs/"]
            .iter()
            .any(|w| small.contains(w))
        {
            return Err(macros());
        }
        if ["activex", "ctrlprops", "customui", "usercustomization"]
            .iter()
            .any(|w| small.contains(w))
        {
            return Err(starts(&p.name));
        }
        if [
            "externallink",
            "xl/connections",
            "querytable",
            "webextension",
        ]
        .iter()
        .any(|w| small.contains(w))
        {
            return Err(outside(&p.name));
        }
    }
    let kind = kind(pieces)?.ok_or_else(|| {
        Refusal::new(
            "other-kind",
            "it is neither a letter nor a table (DOCX, XLSX, ODT, ODS)",
        )
    })?;
    let mut out = Office {
        kind,
        hosts: BTreeSet::new(),
        comments: 0,
        changes: 0,
    };
    let outward = if kind.is_open() {
        Outward::new()
    } else {
        outward(pieces)?
    };
    for p in pieces {
        let (folder, file) = p.name.rsplit_once('/').unwrap_or(("", &p.name));
        let ending = file.rsplit_once('.').map_or("", |(_, e)| e);
        let ending = ending.to_lowercase();
        if p.name == "mimetype" {
            continue;
        }
        match ending.as_str() {
            "xml" | "rels" | "vml" => {
                if kind.is_open() {
                    open_document(p, &mut out)?;
                } else {
                    microsoft(p, &outward, &mut out)?;
                }
            }
            // which pieces are pages, for programs that read the web's way
            "rdf" if kind.is_open() => walk(&p.bytes, &mut |_| Ok(()))?,
            "png" | "jpg" | "jpeg" | "jpe" | "gif" => {
                if !is_picture(&p.bytes) {
                    return Err(unknown(&p.name));
                }
            }
            // fonts Word wraps so that no other program takes them
            "odttf" if folder.ends_with("fonts") => {}
            // the table behind a diagram
            "xlsx" if folder.ends_with("embeddings") && depth == 0 => {
                let limits = Limits {
                    all: 64 * 1024 * 1024,
                    ..LIMITS
                };
                let inner = check_at(
                    &crate::zipped::unzip(&p.bytes, &limits)?,
                    depth.saturating_add(1),
                )?;
                if inner.kind != Kind::Xlsx {
                    return Err(unknown(&p.name));
                }
                out.hosts.extend(inner.hosts);
            }
            "emf" | "wmf" | "emz" | "wmz" => return Err(Refusal::new(
                "old-drawing",
                "a drawing in the file is in an old Windows format (EMF, WMF); put it in as PNG",
            )),
            // a picture LibreOffice names without an ending
            "" if kind.is_open() && is_picture(&p.bytes) => {}
            _ => return Err(unknown(&p.name)),
        }
    }
    Ok(out)
}

/// `true` if the relation says something about the file itself: who made
/// it, on which computer, with which printer.
#[must_use]
pub fn is_private_relation(kind: &str) -> bool {
    matches!(
        local(kind.rsplit('/').next().unwrap_or_default()),
        "attachedTemplate"
            | "core-properties"
            | "custom-properties"
            | "extended-properties"
            | "people"
            | "printerSettings"
            | "thumbnail"
    )
}
