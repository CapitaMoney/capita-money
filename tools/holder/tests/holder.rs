// Capita Money – tool of a key holder
// SPDX-License-Identifier: AGPL-3.0-only

//! Keys and signatures on versions. The transactions: `runtime/src/tests.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use capita_holder::chain::{bytes, in_words};
use capita_holder::{keys, release};
use capita_signers::release::{newest_text, SignedList, FILE};
use sha2::{Digest as _, Sha256};

#[test]
fn a_key_is_made_once_and_for_its_owner_only() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("my.key");
    let public = keys::make(&file).unwrap();
    assert_eq!(capita_signers::public(&keys::read(&file).unwrap()), public);
    assert!(keys::make(&file).is_err(), "never over a key");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(keys::read(&file).unwrap_err().contains("chmod 600"));
}

#[test]
fn signs_only_what_lies_there_and_what_the_others_signed() {
    let t = tempfile::tempdir().unwrap();
    let dist = |name: &str, content: &str| {
        let folder = t.path().join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("p.tar.gz"), content).unwrap();
        let hash = capita_signers::hex(&Sha256::digest(content));
        let list = serde_json::json!({ "v": 1, "version": "1", "number": 1, "commit": "c", "files": { "p.tar.gz": hash } });
        let file = serde_json::json!({ "list": list.to_string(), "signatures": [] });
        fs::write(folder.join(FILE), file.to_string()).unwrap();
        folder
    };
    let (mine, theirs) = (dist("mine", "same"), dist("theirs", "same"));
    assert_eq!(release::sign(&[1; 32], &theirs, None).unwrap().1, 1);
    let with = theirs.join(FILE);
    assert_eq!(release::sign(&[2; 32], &mine, Some(&with)).unwrap().1, 2);
    assert_eq!(release::sign(&[2; 32], &mine, Some(&with)).unwrap().1, 2);
    let trusted: Vec<[u8; 32]> = [1u8, 2]
        .iter()
        .map(|n| capita_signers::unhex(&capita_signers::public(&[*n; 32])).unwrap())
        .collect();
    let read = |f: &std::path::Path| SignedList::parse(&fs::read_to_string(f).unwrap()).unwrap();
    assert!(read(&mine.join(FILE)).proven(&trusted, 2).is_ok());
    assert!(read(&with).proven(&trusted, 2).is_err());
    // with the same act they name it for the chain
    let hash = read(&mine.join(FILE)).hash();
    let (number, names) = read(&mine.join(FILE)).naming(&trusted, 2).unwrap();
    assert_eq!((number, names.len()), (1, 2));
    assert!(names.is_sorted());
    let text = newest_text(1, &hash);
    assert!(names.iter().all(|(key, sig)| {
        let seed = [1u8, 2].map(|n| [n; 32]);
        seed.iter()
            .any(|s| capita_signers::sign_bytes(s, text.as_bytes()) == (*key, *sig))
    }));
    assert!(read(&with).naming(&trusted, 2).is_err());
    // rubbish somebody put beside the real signatures is dropped
    let mut padded = read(&with);
    for n in 0..70 {
        padded.signatures.insert(
            0,
            capita_signers::Signed {
                key: capita_signers::public(&[n; 32]),
                sig: "00".repeat(64),
            },
        );
    }
    let with_rubbish = t.path().join("padded.json");
    fs::write(&with_rubbish, serde_json::to_string(&padded).unwrap()).unwrap();
    assert_eq!(
        release::sign(&[2; 32], &mine, Some(&with_rubbish))
            .unwrap()
            .1,
        2
    );
    // somebody else's build differs
    let other = dist("other", "not the same");
    assert!(release::sign(&[2; 32], &other, Some(&with))
        .unwrap_err()
        .contains("do not sign"));
    // a file changed after the build
    fs::write(mine.join("p.tar.gz"), "changed").unwrap();
    assert!(release::sign(&[1; 32], &mine, None)
        .unwrap_err()
        .contains("not signed"));
}

#[test]
fn what_it_cannot_read_it_says_so() {
    assert!(in_words(&[4, 0, 1, 2]).contains("cannot read"));
    assert!(in_words(&[]).contains("cannot read"));
    assert!(in_words(&[0, 9, 1]).contains("cannot read"));
    assert_eq!(bytes("0x0aFF").unwrap(), [10, 255]);
    assert!(bytes("0x0").is_err() && bytes("zz").is_err());
}
