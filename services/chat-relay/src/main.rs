// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-chat-relay <configuration file>` – runs a relay of the verified
//! chat until it is stopped (SIGINT, SIGTERM). See the library for the
//! configuration.

use std::path::Path;
use std::process::ExitCode;

use capita_chat_relay::{spawn, stun, Settings};

const USAGE: &str = "usage: capita-chat-relay <configuration file>";

async fn run() -> Result<(), String> {
    let path = std::env::args().nth(1).ok_or(USAGE)?;
    let settings = Settings::load(Path::new(&path))?;
    let server = spawn(&settings).await?;
    eprintln!(
        "capita-chat-relay: {} (http {:?}, https {:?}, quic {:?})",
        settings.public_urls.join(", "),
        server.http_addr(),
        server.https_addr(),
        server.quic_addr()
    );
    if let Some(at) = settings.stun {
        let socket = tokio::net::UdpSocket::bind(at)
            .await
            .map_err(|e| format!("stun {at}: {e}"))?;
        eprintln!("capita-chat-relay: stun {at}");
        tokio::spawn(stun::serve(socket));
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    eprintln!("capita-chat-relay: stopping");
    server.shutdown().await.map_err(|e| e.to_string())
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
            eprintln!("capita-chat-relay: {e}");
            ExitCode::FAILURE
        }
    }
}
