// SPDX-License-Identifier: AGPL-3.0-only
//! Large files with the service itself (ADR 0130): the operator keeps a
//! file with the program's own command, while it runs; everybody gets it,
//! no faster than the operator allows. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use capita_chat_mailbox::{start, unhex, Settings};
use capita_chat_net::files::fetch::{fetch, Wish};
use capita_chat_net::files::store::{FileStore as _, MemoryFiles};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::NetError;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_of_the_operator_is_given_at_the_speed_allowed() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mailbox-files");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    std::fs::write(dir.join("accounts.toml"), "").unwrap();
    let config = dir.join("host.toml");
    let text = format!(
        "data_dir = \"data\"\nrules = \"{}\"\nkey_file = \"key\"\nbind = [\"127.0.0.1:0\"]\n\
         [files]\ndir = \"files\"\nmax_gb = 1\nmax_mbit = 40\n\
         [chain]\naudience = \"{}\"\naccounts_file = \"accounts.toml\"\n",
        rules.display(),
        "00".repeat(32),
    );
    std::fs::write(&config, text).unwrap();
    let settings = Settings::load(&config).unwrap();
    settings.secret(true).unwrap();
    let running = start(&settings).await.unwrap();

    let song: Vec<u8> = (0..5_000_000u32).map(|i| i.to_le_bytes()[1]).collect();
    std::fs::write(dir.join("song.mp3"), &song).unwrap();
    let program = |what: &str, which: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_capita-chat-mailbox"))
            .args([config.to_str().unwrap(), what, which])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let name = program("keep", dir.join("song.mp3").to_str().unwrap());
    let id = unhex::<32>(&name).unwrap();

    let me = IrohTransport::bind(IrohConfig {
        secret: [5; 32],
        direct: true,
        bind: vec!["127.0.0.1:0".parse().unwrap()],
        ..IrohConfig::default()
    })
    .await
    .unwrap();
    let store = Arc::new(MemoryFiles::new(1 << 30));
    let mut wish = Wish::whole(id, 5_000_000, vec![running.host.hop()]);
    let begin = Instant::now();
    fetch(&me, &wish, &store).await.unwrap();
    // 5 MB at 40 Mbit/s: one second
    let took = begin.elapsed().as_secs_f64();
    assert!((0.8..5.0).contains(&took), "{took}");
    let count = store.list(&id).unwrap().count();
    let got: Vec<u8> = (0..count)
        .flat_map(|i| store.piece(&id, i).unwrap())
        .collect();
    assert!(got == song);

    // what it does not have, and what it was not told to want
    wish.id = [1; 32];
    assert!(matches!(
        fetch(&me, &wish, &store).await,
        Err(NetError::Unreachable(_))
    ));
    program("drop", name.trim());
    let again = Command::new(env!("CARGO_BIN_EXE_capita-chat-mailbox"))
        .args([config.to_str().unwrap(), "drop", name.trim()])
        .output();
    assert!(!again.unwrap().status.success());
    running.host.shutdown().await;
}
