// SPDX-License-Identifier: AGPL-3.0-only
//! What strangers send, broken in every way a dice finds (task 2.69,
//! `tools/hostile`): nothing here may crash or hang.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, missing_docs)]

use capita_hostile::{feed, rounds};

use capita_mrtd::{aa, digests::GroupDigests, groups, mrz, pa, tlv};
use std::path::Path;

fn file(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

#[test]
fn chips() {
    let (dg1, dg2) = (file("dg1.bin"), file("dg2.bin"));
    let (dg14, dg15) = (file("proof/dg14.bin"), file("proof/dg15.bin"));
    let sods = [file("sod.bin"), file("proof/sod.bin")];
    let trust = pa::TrustList::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"));
    feed("dg1", std::slice::from_ref(&dg1), rounds(30_000), |b| {
        if let Ok(text) = groups::mrz_text(b) {
            let _ = mrz::parse(&text);
        }
    });
    let zone = groups::mrz_text(&dg1).unwrap();
    feed("mrz", &[zone.into_bytes()], rounds(30_000), |b| {
        let _ = mrz::parse(&String::from_utf8_lossy(b));
    });
    feed("dg2", &[dg2], rounds(30_000), |b| {
        let _ = groups::face_image(b);
    });
    feed("dg14", &[dg14], rounds(30_000), |b| {
        let _ = aa::needs_chip_authentication(b);
    });
    feed("dg15", std::slice::from_ref(&dg15), rounds(5_000), |b| {
        let _ = aa::dg15_key(b);
        let _ = aa::active_authentication(b, None, &[1; 8], &[2; 64]);
    });
    feed("signature", &[vec![3; 64]], rounds(3_000), |b| {
        let _ = aa::active_authentication(&dg15, None, &[1; 8], b);
    });
    feed(
        "digests",
        &[GroupDigests::of(b"x").to_bytes().to_vec()],
        rounds(5_000),
        |b| {
            if let Some(read) = GroupDigests::from_bytes(b) {
                assert_eq!(read.to_bytes().as_slice(), b);
            }
        },
    );
    feed("sod", &sods, rounds(3_000), |b| {
        let _ = pa::master_list(b);
        if let Ok(trust) = &trust {
            let _ = pa::passive_authentication(b, &[(1, &dg1)], trust);
        }
    });
}

/// Boxes in boxes, as deep as sixteen megabytes allow: refused, not a stack
/// that overflows and takes the service with it.
#[test]
fn boxes_in_boxes() {
    let mut nested = Vec::new();
    for depth in 0..200_000_usize {
        // Written from the inside out, turned round below.
        let len = nested.len();
        if len < 0x80 {
            nested.push(u8::try_from(len).unwrap());
        } else {
            nested.extend([
                u8::try_from(len & 0xff).unwrap(),
                u8::try_from((len >> 8) & 0xff).unwrap(),
                u8::try_from(len >> 16).unwrap(),
                0x83,
            ]);
        }
        nested.push(if depth == 199_999 { 0x75 } else { 0x30 });
    }
    nested.reverse();
    assert!(tlv::one(&nested).is_ok());
    assert!(groups::face_image(&nested).is_err());
}
