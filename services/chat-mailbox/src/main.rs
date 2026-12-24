// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-chat-mailbox` – mailbox and forum keeper of the verified chat.
//!
//! ```text
//! capita-chat-mailbox <configuration file>         run until SIGINT/SIGTERM
//! capita-chat-mailbox <configuration file> key     make the network key if missing,
//!                                                  print the hop (hop.toml) devices need
//! capita-chat-mailbox <configuration file> check   read configuration, rules and members
//! capita-chat-mailbox <configuration file> keep <file>     keep a file of one's own and
//!                                                          give it to everybody ([files])
//! capita-chat-mailbox <configuration file> drop <name>     and not any more
//! ```
//!
//! While it runs, `<data_dir>/hop.toml` holds where it can be reached now
//! (key, relays, direct addresses); devices put it into their reach cards.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use capita_chat_mailbox::{
    content_rules, hex, planned_hop, start, unhex, write_private, ChatValues, HopFile, Members,
    Settings,
};
use capita_chat_net::files::folder::Mark;

const USAGE: &str =
    "usage: capita-chat-mailbox <configuration file> [key | check | keep <file> | drop <name>]";

async fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let settings = Settings::load(Path::new(&path))?;
    match args.next().as_deref() {
        Some("key") => {
            print!("{}", HopFile::text(&planned_hop(&settings, true)?)?);
            return Ok(());
        }
        Some("check") => {
            let v = ChatValues::read(&settings.rules)?;
            let (members, audience, trusted) = settings.chain.open(&v).await?;
            planned_hop(&settings, false)?;
            settings.roots()?;
            println!("rules: {v:?}");
            if settings.content.is_some() {
                println!("texts: {:?}", content_rules(&settings.rules)?);
            }
            println!("chain: 0x{}", hex(&audience.0));
            println!("identity services: {}", trusted.issuers.len());
            if let Members::File(file) = &*members {
                println!("accounts: {}", file.len());
            }
            return Ok(());
        }
        Some(what @ ("keep" | "drop")) => {
            let which = args.next().ok_or(USAGE)?;
            let files = settings.files.as_ref().ok_or("no [files] section")?;
            let store = files.open()?;
            if what == "keep" {
                let id = store.add(Path::new(&which)).map_err(|e| e.to_string())?;
                store
                    .mark(&id, Mark::Own, true)
                    .map_err(|e| e.to_string())?;
                println!("{}", hex(&id));
            } else {
                // The running host lets it go after 30 days, unless an offer
                // names it.
                let id = unhex(&which)?;
                store
                    .mark(&id, Mark::Own, false)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        Some(other) => return Err(format!("unknown command {other}; {USAGE}")),
        None => {}
    }
    let running = start(&settings).await?;
    if !running.online {
        eprintln!("capita-chat-mailbox: no relay reached yet; direct connections only for now");
    }
    let hop_file = settings.data_dir.join("hop.toml");
    let mut shown = String::new();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    loop {
        let text = HopFile::text(&running.host.hop())?;
        if text != shown {
            write_private(&hop_file, text.as_bytes())?;
            eprintln!("capita-chat-mailbox: reachable as\n{text}");
            shown = text;
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
            () = tokio::time::sleep(Duration::from_secs(600)) => {}
        }
    }
    eprintln!("capita-chat-mailbox: stopping");
    running.host.shutdown().await;
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capita-chat-mailbox: {e}");
            ExitCode::FAILURE
        }
    }
}
