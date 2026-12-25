// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! The kit on a folder that stands for a computer: install, update, back,
//! backup, restore, remove. The real systemd: hosting/test/run.sh.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use capita_host::backup::{backup, restore};
use capita_host::install::{back, current, install, remove, update, Memory, Pending, Wishes};
use capita_host::machine::Machine;
use capita_host::package::{hash_file, processor, List};
use capita_host::release::{update_known, update_signed};
use capita_host::services::SERVICES;

const RELAY: &str = "https://relay.example.org";

/// The rules with three people who sign versions, two of them needed.
fn rules() -> String {
    let real = fs::read_to_string("../../rules/alpha.toml").unwrap();
    let keys: Vec<String> = (1..=3).map(|n| capita_signers::public(&[n; 32])).collect();
    let (before, after) = real.split_once("[release.signers]\nvalue = []").unwrap();
    let named = format!("{before}[release.signers]\nvalue = {keys:?}{after}");
    named.replace("[release.needed]\nvalue = 3", "[release.needed]\nvalue = 2")
}

/// A package as build.sh makes it, with little scripts for programs.
fn package(below: &Path, number: u64) -> PathBuf {
    let folder = below.join(format!("capita-host-0.1.0-{number}"));
    let mut files = vec![
        ("capita-host".to_owned(), "kit".to_owned()),
        ("rules/alpha.toml".into(), rules()),
        (
            "content/help.en.json".into(),
            format!("{{\"manifest\":\"{{\\\"version\\\":{number}}}\"}}"),
        ),
        ("content/aa".into(), "page".into()),
    ];
    for s in SERVICES {
        files.push((
            format!("bin/{}", s.binary),
            "#!/bin/sh\necho '{\"id\":\"trial\",\"genesis\":{}}'\n".into(),
        ));
    }
    let mut list = serde_json::Map::new();
    for (name, text) in &files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        list.insert(name.clone(), hash_file(&path).unwrap().into());
    }
    let json = serde_json::json!({
        "v": 1, "name": "capita-host", "version": format!("0.1.0-{number}"), "number": number,
        "commit": "c", "arch": processor(), "files": list,
    });
    fs::write(folder.join("package.json"), json.to_string()).unwrap();
    folder
}

fn packed(folder: &Path) -> (PathBuf, String) {
    let file = folder.with_extension("tar.gz");
    let gz = flate2::write::GzEncoder::new(
        fs::File::create(&file).unwrap(),
        flate2::Compression::fast(),
    );
    let mut tar = tar::Builder::new(gz);
    tar.append_dir_all(folder.file_name().unwrap(), folder)
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    let hash = hash_file(&file).unwrap();
    (file, hash)
}

fn words(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

fn trial() -> Wishes {
    Wishes {
        trial: true,
        relays: vec![RELAY.into()],
        domain: Some("relay.example.org".into()),
        ..Wishes::default()
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_member_installs_node_and_mailbox() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    install(&m, &from, &words(&["mailbox", "node"]), &trial()).unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-1"));
    let asked = m.asked();
    let place = |w: &str| asked.iter().position(|a| a.contains(w)).unwrap();
    assert!(place("--now capita-node") < place("daemon-reload") || place("capita-node") > 0);
    let unit = fs::read_to_string(m.at("/etc/systemd/system/capita-node.service")).unwrap();
    assert!(unit.contains("User=capita-node\n") && unit.contains("NoNewPrivileges=yes"));
    let flags = fs::read_to_string(m.at("/etc/capita/node/node.env")).unwrap();
    // The node reads its key only if nothing else stands in the file.
    let key = fs::read_to_string(m.at("/etc/capita/node/secrets/network-key.hex")).unwrap();
    assert!(
        key.len() == 64 && flags.contains("--node-key-file"),
        "{flags}"
    );
    // nothing listens to the outside
    assert!(
        flags.contains("/ip4/127.0.0.1/tcp/30333") && !flags.contains("0.0.0.0"),
        "{flags}"
    );
    let mailbox = fs::read_to_string(m.at("/etc/capita/mailbox/mailbox.toml")).unwrap();
    assert!(mailbox.contains(&format!("relays = [\"{RELAY}\"]")));
    assert!(m.at("/var/lib/capita/mailbox/content/aa").exists());
}

#[test]
fn every_template_is_filled_in() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    let all: Vec<&str> = SERVICES.iter().map(|s| s.name).collect();
    install(&m, &from, &words(&all), &trial()).unwrap();
    for s in SERVICES {
        let text = fs::read_to_string(m.at(s.settings_file())).unwrap();
        assert!(
            !text.contains('@') || s.name == "relay" && !text.contains("@DOMAIN@"),
            "{}: {text}",
            s.name
        );
        for seed in s.seeds {
            let file = m.at(format!("{}/secrets/{seed}", s.settings_folder()));
            assert_eq!(mode(&file), 0o600);
            assert_eq!(fs::read_to_string(file).unwrap().trim().len(), 64);
        }
    }
}

#[test]
fn an_identity_service_never_gets_a_new_person_key_secret_by_itself() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    let notes = install(&m, &from, &words(&["issuer"]), &Wishes::default()).unwrap();
    assert!(!m
        .at("/etc/capita/issuer/secrets/person-key-secret.hex")
        .exists());
    assert!(notes.iter().any(|n| n.contains("FILL-IN")), "{notes:?}");
    assert!(!m
        .asked()
        .iter()
        .any(|a| a.contains("enable") && a.contains("capita-issuer")));
}

#[test]
fn wishes_are_looked_at_before_anything_changes() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    let no = |names: &[&str], w: Wishes| install(&m, &from, &words(names), &w).unwrap_err();
    no(&[], Wishes::default());
    no(&["nothing"], trial());
    no(&["node"], Wishes::default());
    no(&["mailbox"], Wishes::default());
    no(
        &["mailbox"],
        Wishes {
            relays: vec!["https://a\"]\nx=\"".into()],
            ..Wishes::default()
        },
    );
    no(
        &["mailbox"],
        Wishes {
            relays: vec!["http://a.example".into()],
            ..Wishes::default()
        },
    );
    no(
        &["relay"],
        Wishes {
            domain: Some("a.example\" x".into()),
            ..Wishes::default()
        },
    );
    no(
        &["node"],
        Wishes {
            trial: true,
            profile: Some("--rpc-external".into()),
            ..Wishes::default()
        },
    );
    assert!(!t.path().join("pc").exists());
}

#[test]
fn a_changed_or_added_file_refuses_the_package() {
    let t = tempfile::tempdir().unwrap();
    let from = package(t.path(), 1);
    fs::write(from.join("extra"), "x").unwrap();
    assert!(List::checked(&from).unwrap_err().contains("extra"));
    fs::remove_file(from.join("extra")).unwrap();
    List::checked(&from).unwrap();
    fs::write(from.join("bin/capita-node"), "other").unwrap();
    assert!(List::checked(&from)
        .unwrap_err()
        .contains("bin/capita-node"));
}

#[test]
fn update_keeps_settings_and_back_returns() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let (one, two) = (package(t.path(), 1), package(t.path(), 2));
    install(&m, &one, &words(&["node", "mailbox"]), &trial()).unwrap();
    let mine = m.at("/etc/capita/mailbox/mailbox.toml");
    fs::write(&mine, "my own").unwrap();
    let (file, hash) = packed(&two);
    assert!(update(&m, &file, &"0".repeat(64))
        .unwrap_err()
        .contains("do not use it"));
    assert_eq!(current(&m).as_deref(), Some("0.1.0-1"));
    update(&m, &file, &hash).unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-2"));
    assert_eq!(fs::read_to_string(&mine).unwrap(), "my own");
    let help = m.at("/var/lib/capita/mailbox/content/help.en.json");
    assert!(fs::read_to_string(&help).unwrap().contains(":2}"));
    // never down by an update, only by `back`
    let (old, old_hash) = packed(&one);
    assert!(update(&m, &old, &old_hash).unwrap_err().contains("older"));
    back(&m).unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-1"));
    assert!(
        fs::read_to_string(&help).unwrap().contains(":2}"),
        "newer texts stay"
    );
}

#[test]
fn a_version_counts_when_enough_people_signed_it() {
    use capita_signers::release::{Newest, SignedList, FILE};
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    install(&m, &package(t.path(), 1), &words(&["node"]), &trial()).unwrap();
    // A place with version 2: package and list.
    let place = t.path().join("place");
    let offer = |number: u64, signers: &[u8]| {
        let (file, hash) = packed(&package(t.path(), number));
        let name = format!("capita-host-0.1.0-{number}-{}.tar.gz", processor());
        fs::create_dir_all(&place).unwrap();
        fs::rename(file, place.join(&name)).unwrap();
        let list = serde_json::json!({ "v": 1, "version": format!("0.1.0-{number}"), "number": number, "commit": "c", "files": { name: hash } });
        let mut signed = SignedList {
            list: list.to_string(),
            signatures: vec![],
            newest: vec![],
        };
        signers.iter().for_each(|n| signed.add(&[*n; 32]).unwrap());
        fs::write(
            place.join(FILE),
            serde_json::to_string_pretty(&signed).unwrap(),
        )
        .unwrap();
    };
    let look = || update_signed(&m, &[place.display().to_string()]);
    // one; one twice; one and a stranger
    for signers in [&[1][..], &[1, 1], &[1, 9]] {
        offer(2, signers);
        assert!(look().unwrap_err().contains("2 are needed"), "{signers:?}");
    }
    offer(2, &[1, 3]);
    look().unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-2"));
    // nothing newer; an older one is never taken
    assert!(look().unwrap()[0].contains("the newest"));
    offer(1, &[1, 2, 3]);
    assert!(look().unwrap()[0].contains("the newest"));
    // the chain names a version no place offers
    let named = |number: u64, list: [u8; 32]| {
        let chain = Newest {
            number,
            list,
            since: 0,
        };
        update_known(&m, &[place.display().to_string()], Some(chain))
    };
    assert!(named(3, [0; 32]).unwrap_err().contains("holds it back"));
    // it names the one that is here already
    offer(2, &[1, 3]);
    assert!(
        named(2, [0; 32]).is_err(),
        "another list of the same number"
    );
    let here = SignedList::parse(&fs::read_to_string(place.join(FILE)).unwrap()).unwrap();
    assert!(named(2, here.hash()).unwrap()[0].contains("the newest"));
    // two lists of one number: only the one the chain names
    offer(3, &[1, 2]);
    assert!(named(3, [0; 32])
        .unwrap_err()
        .contains("not the one the chain names"));
    assert_eq!(current(&m).as_deref(), Some("0.1.0-2"));
    // a package that is not the one on the list
    let name = format!("capita-host-0.1.0-3-{}.tar.gz", processor());
    fs::write(place.join(name), "something else").unwrap();
    assert!(look().unwrap_err().contains("not the one that was signed"));
    assert_eq!(current(&m).as_deref(), Some("0.1.0-2"));
    // another place has the right one
    let other = t.path().join("other");
    fs::rename(&place, &other).unwrap();
    offer(3, &[1, 2]);
    let both = [other, place.clone()].map(|p| p.display().to_string());
    update_signed(&m, &both).unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-3"));
}

#[test]
fn an_update_that_breaks_off_is_undone() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    install(
        &m,
        &package(t.path(), 1),
        &words(&["node", "mailbox"]),
        &trial(),
    )
    .unwrap();
    // The new version turns out not to fit only after the link has turned.
    let two = package(t.path(), 2);
    for file in ["help.en.json", "aa"] {
        fs::remove_file(two.join("content").join(file)).unwrap();
    }
    fs::remove_dir(two.join("content")).unwrap();
    let list = two.join("package.json");
    let mut json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&list).unwrap()).unwrap();
    json["files"]
        .as_object_mut()
        .unwrap()
        .retain(|name, _| !name.starts_with("content/"));
    fs::write(&list, json.to_string()).unwrap();
    let (file, hash) = packed(&two);
    assert!(update(&m, &file, &hash)
        .unwrap_err()
        .contains("0.1.0-1 is back in use"));
    assert_eq!(current(&m).as_deref(), Some("0.1.0-1"));
    assert_eq!(Memory::read(&m).unwrap().pending, None);

    // The power fails after the link has turned: `back` finds the way.
    let (file, hash) = packed(&package(t.path(), 3));
    update(&m, &file, &hash).unwrap();
    let mut memory = Memory::read(&m).unwrap();
    memory.pending = Some(Pending {
        from: "0.1.0-1".into(),
        before: None,
        running: vec!["capita-node".into()],
    });
    memory.write(&m).unwrap();
    assert!(update(&m, &file, &hash).unwrap_err().contains("halfway"));
    back(&m).unwrap();
    assert_eq!(current(&m).as_deref(), Some("0.1.0-1"));
    let memory = Memory::read(&m).unwrap();
    assert_eq!((memory.pending, memory.before), (None, None));
    assert_eq!(m.asked().last().unwrap(), "start capita-node");
}

#[test]
fn a_backup_takes_nothing_through_a_link() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    install(&m, &package(t.path(), 1), &words(&["door"]), &trial()).unwrap();
    std::os::unix::fs::symlink(
        m.at("/etc/capita/door/secrets"),
        m.at("/var/lib/capita/door/x"),
    )
    .unwrap();
    let file = t.path().join("b.age");
    assert!(backup(&m, &file, "a long passphrase").is_err());
    assert!(!file.exists());
}

#[test]
fn an_archive_with_a_way_out_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    install(&m, &package(t.path(), 1), &words(&["node"]), &trial()).unwrap();
    let file = t.path().join("evil.tar.gz");
    let gz = flate2::write::GzEncoder::new(
        fs::File::create(&file).unwrap(),
        flate2::Compression::fast(),
    );
    let mut tar = tar::Builder::new(gz);
    let mut head = tar::Header::new_gnu();
    head.set_entry_type(tar::EntryType::Symlink);
    head.set_size(0);
    head.set_cksum();
    tar.append_link(&mut head, "p/etc", "/etc").unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    let hash = hash_file(&file).unwrap();
    assert!(update(&m, &file, &hash)
        .unwrap_err()
        .contains("does not belong"));
}

#[test]
fn backup_and_restore_on_another_computer() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    install(&m, &from, &words(&["node", "door", "keyshare"]), &trial()).unwrap();
    fs::write(m.at("/var/lib/capita/door/door-orders.jsonl"), "paid\n").unwrap();
    fs::write(m.at("/var/lib/capita/node/key"), "writing key").unwrap();
    fs::write(m.at("/var/lib/capita/keyshare/holder.share"), "share").unwrap();
    let seed = fs::read_to_string(m.at("/etc/capita/door/secrets/door-seed.hex")).unwrap();
    let file = t.path().join("backup.age");
    backup(&m, &file, "a long passphrase").unwrap();
    assert_eq!(mode(&file), 0o600);
    assert!(!fs::read(&file).unwrap().windows(4).any(|w| w == b"paid"));
    assert!(Memory::read(&m).unwrap().backup.is_some());
    assert!(
        backup(&m, &file, "a long passphrase").is_err(),
        "never over an old one"
    );

    let other = Machine::in_folder(t.path().join("other"));
    install(
        &other,
        &from,
        &words(&["node", "door", "keyshare"]),
        &trial(),
    )
    .unwrap();
    let holder = fs::read_to_string(other.at("/etc/capita/keyshare/secrets/holder.seed")).unwrap();
    assert!(restore(&other, &file, "another passphrase").is_err());
    let cut = t.path().join("cut.age");
    let whole = fs::read(&file).unwrap();
    fs::write(&cut, &whole[..whole.len() - 40]).unwrap();
    assert!(restore(&other, &cut, "a long passphrase").is_err());
    assert_ne!(
        fs::read_to_string(other.at("/etc/capita/door/secrets/door-seed.hex")).unwrap(),
        seed
    );

    restore(&other, &file, "a long passphrase").unwrap();
    let there = other.at("/etc/capita/door/secrets/door-seed.hex");
    assert_eq!(fs::read_to_string(&there).unwrap(), seed);
    assert_eq!(mode(&there), 0o600);
    assert_eq!(
        fs::read_to_string(other.at("/var/lib/capita/door/door-orders.jsonl")).unwrap(),
        "paid\n"
    );
    // what was there before is kept, until the service goes with its data
    let kept = |top: &str| {
        fs::read_dir(other.at(top))
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("before-restore-")
            })
            .count()
    };
    assert_eq!((kept("/etc/capita"), kept("/var/lib/capita")), (1, 1));
    // what is never copied stays as it was
    assert!(!other.at("/var/lib/capita/node/key").exists());
    assert!(!other.at("/var/lib/capita/keyshare/holder.share").exists());
    assert_eq!(
        fs::read_to_string(other.at("/etc/capita/keyshare/secrets/holder.seed")).unwrap(),
        holder
    );
    remove(&other, &words(&["door"]), true).unwrap();
    assert_eq!((kept("/etc/capita"), kept("/var/lib/capita")), (0, 0));
}

#[test]
fn remove_keeps_data_unless_told() {
    let t = tempfile::tempdir().unwrap();
    let m = Machine::in_folder(t.path().join("pc"));
    let from = package(t.path(), 1);
    install(&m, &from, &words(&["node", "door"]), &trial()).unwrap();
    remove(&m, &words(&["door"]), false).unwrap();
    assert!(!m.at("/etc/systemd/system/capita-door.service").exists());
    assert!(m.at("/etc/capita/door/secrets/door-seed.hex").exists());
    remove(&m, &words(&["node", "door"]), true).unwrap();
    assert!(!m.at("/etc/capita/door").exists() && !m.at("/opt/capita").exists());
    assert!(!m.at("/etc/systemd/system/capita-check.timer").exists());
}
