// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Letters and tables to fill in: DOCX, XLSX, ODT, ODS and their templates.
//!
//! What may be in one says `capita_safe::office`. Here it is written anew:
//! without the names of who wrote it, their computer and printer; pictures
//! drawn anew; every piece of XML without comments and instructions.

use crate::{many, picture, Good, Kind, Made, Role, Said};
use capita_safe::office::{check, is_private_relation, kind, Kind as Office};
use capita_safe::xml::{local, rewrite, Fate, Tag, Writer};
use capita_safe::zipped::{zip, Piece};
use capita_safe::Refusal;
use std::collections::BTreeSet;

/// Pieces that say something about the writer or are only for one program.
fn is_private(name: &str) -> bool {
    let small = name.to_lowercase();
    small.starts_with("docprops/")
        || small.starts_with("thumbnails/")
        || small.starts_with("configurations2/")
        || small.contains("printersettings")
        || small.starts_with("meta-inf/documentsignatures")
        || small.starts_with("_xmlsignatures/")
        || small == "layout-cache"
        // names and accounts of those who wrote comments
        || small == "word/people.xml"
        // what Office draws from an SVG lies beside it as PNG
        || small.ends_with(".svg")
        || (small.starts_with("customxml/") && !small.contains("/_rels/"))
        || small.starts_with("customxml/_rels/")
        // LibreOffice writes an empty list of programs
        || small == "basic/script-lc.xml"
        || small.ends_with("/script-lb.xml")
        || small == "manifest.rdf"
}

/// A relation or a list entry that belongs to a piece that goes.
fn leads_to_private(target: &str) -> bool {
    let bare = target.trim_start_matches(['/', '.']);
    is_private(bare)
        || is_private(&format!(
            "customXml/{}",
            bare.trim_start_matches("customXml/")
        )) && bare.starts_with("customXml/")
}

fn microsoft(piece: &Piece, gone: &mut BTreeSet<String>) -> Result<Vec<u8>, Refusal> {
    let relations = piece.name.to_lowercase().ends_with(".rels");
    let types = piece.name == "[Content_Types].xml";
    let mut judge = |tag: &mut Tag| {
        let name = tag.local().to_owned();
        if relations && name == "Relationship" {
            let private = tag.only("Type")?.is_some_and(is_private_relation)
                || (tag.only("TargetMode")? != Some("External")
                    && tag.only("Target")?.is_some_and(leads_to_private));
            if private {
                gone.insert(format!(
                    "{}#{}",
                    piece.name,
                    tag.get("Id").unwrap_or_default()
                ));
                return Ok(Fate::Drop);
            }
        }
        if types && name == "Override" && tag.only("PartName")?.is_some_and(leads_to_private) {
            return Ok(Fate::Drop);
        }
        Ok(match name.as_str() {
            // the template on the writer's disk, the path of the file, names
            "attachedTemplate" | "absPath" | "fileSharing" | "rsids" | "docVars" | "svgBlip"
            | "dataBinding" => Fate::Drop,
            "pageSetup" | "legacyDrawingHF" => {
                tag.attributes
                    .retain(|(n, _)| !(name == "pageSetup" && n.ends_with(":id")));
                Fate::Keep
            }
            _ => {
                // numbers of single sittings of the writer; who counted last;
                // the accounts of those who wrote comments
                let person = name == "person";
                tag.attributes.retain(|(n, _)| {
                    let n = local(n);
                    !n.starts_with("rsid")
                        && n != "refreshedBy"
                        && !(person && matches!(n, "userId" | "providerId"))
                });
                Fate::Keep
            }
        })
    };
    rewrite(&piece.bytes, &mut judge)
}

fn open_document(piece: &Piece) -> Result<Vec<u8>, Refusal> {
    let list = piece.name == "META-INF/manifest.xml";
    let settings = piece.name.ends_with("settings.xml");
    rewrite(&piece.bytes, &mut |tag| {
        let name = tag.local();
        if list && name == "file-entry" && tag.get("full-path").is_some_and(is_private) {
            return Ok(Fate::Drop);
        }
        if settings && name == "config-item" {
            let about = tag.get("name").unwrap_or_default();
            if ["Printer", "Database", "Rsid", "Redline", "Embed"]
                .iter()
                .any(|w| about.contains(w))
            {
                return Ok(Fate::Drop);
            }
        }
        // empty lists of programs
        Ok(if matches!(name, "scripts" | "event-listeners") {
            Fate::Unwrap
        } else {
            Fate::Keep
        })
    })
}

/// Who made it and when, as LibreOffice wants it: nobody.
fn no_meta() -> Vec<u8> {
    let mut w = Writer::new();
    let office = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
    w.open(
        "office:document-meta",
        [("xmlns:office", office), ("office:version", "1.3")],
    );
    w.open("office:meta", []);
    w.done()
}

fn clean(pieces: Vec<Piece>, open: bool) -> Result<Vec<Piece>, Refusal> {
    let mut gone = BTreeSet::new();
    let mut out = Vec::with_capacity(pieces.len());
    for mut p in pieces {
        if is_private(&p.name) {
            continue;
        }
        let ending = crate::ending(&p.name);
        p.bytes = match ending.as_str() {
            _ if open && p.name.rsplit('/').next() == Some("meta.xml") => no_meta(),
            "xml" | "rels" | "vml" if open => open_document(&p)?,
            "xml" | "rels" | "vml" => microsoft(&p, &mut gone)?,
            "png" | "jpg" | "jpeg" | "jpe" | "gif" => picture::inner(&p.bytes)?,
            "" if picture::is_picture(&p.bytes) => picture::inner(&p.bytes)?,
            "xlsx" => {
                let inner = capita_safe::zipped::unzip(&p.bytes, &capita_safe::office::LIMITS)?;
                // looked at here, so that a table in a table in a table ends
                check(&inner)?;
                let deeper = inner.iter().any(|q| q.name.ends_with(".xlsx"));
                if deeper {
                    return Err(Refusal::too_much("files inside files"));
                }
                zip(&clean(inner, false)?)?
            }
            _ => p.bytes,
        };
        out.push(p);
    }
    Ok(out)
}

/// Makes a letter or a table ready.
pub(crate) fn make(pieces: Vec<Piece>) -> Result<Good, Said> {
    let what = kind(&pieces)?
        .ok_or_else(|| Refusal::new("other-kind", "it is neither a letter nor a table"))?;
    // programs are looked for before anything is left out: whoever has them
    // in the file shall know
    if let Err(no) = check(&pieces) {
        if matches!(no.code, "macros" | "starts-programs" | "locked") {
            return Err(no.into());
        }
    }
    let had = pieces
        .iter()
        .any(|p| p.name.to_lowercase().starts_with("docprops/") || p.name == "meta.xml");
    let pieces = clean(pieces, what.is_open())?;
    let found = check(&pieces)?;
    let mut good = Good::new(Kind::Practical);
    good.fact(
        "office",
        match what {
            Office::Docx | Office::Odt => "letter",
            Office::Dotx | Office::Ott => "template for letters",
            Office::Xlsx | Office::Ods => "table",
            Office::Xltx | Office::Ots => "template for tables",
        },
    );
    if had {
        good.note(
            "names-removed",
            "the names of writer, firm and computer in the file's notes are gone",
        );
    }
    if found.comments > 0 {
        good.note(
            "comments",
            format!(
                "still in it, with the names of who wrote them: {}",
                many(found.comments, "comment")
            ),
        );
    }
    if found.changes > 0 {
        good.note(
            "changes",
            "changes are still marked in it: a buyer sees what was deleted. Accept them all, save, try again",
        );
    }
    if !found.hosts.is_empty() {
        let hosts: Vec<String> = found.hosts.into_iter().take(20).collect();
        good.note(
            "links",
            format!("links in it lead to: {}", hosts.join(", ")),
        );
    }
    let mut made = Made::new(Role::Work, what.ending(), "", zip(&pieces)?);
    made.mime = what.mime().into();
    good.files.push(made);
    Ok(good)
}
