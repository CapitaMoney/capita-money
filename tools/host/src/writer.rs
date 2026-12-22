// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! The keys of a node that writes blocks (ADR 0049). They are made in the
//! node, which answers such questions only on a door of their own. Every
//! program and – through the browser – every web page on this computer could
//! knock there, so the door is open only for the moment it is needed.

use std::fs;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::check::is_hash;
use crate::install::{Memory, Notes};
use crate::machine::{said, Machine};

/// Gone with the next start of the computer, whatever happens.
const DOOR: &str = "/run/systemd/system/capita-node.service.d/writer-keys.conf";

/// Makes new keys in the node here, bound to `account`, and says what the
/// app needs to register them.
///
/// # Errors
/// No node here, not an account, or the node gives none.
pub fn keys(machine: &Machine, account: &str) -> Result<Notes, String> {
    machine.may_change()?;
    if !is_hash(account) {
        return Err("the account: 0x and 64 hexadecimal digits, as the app shows it".into());
    }
    let memory = Memory::read(machine)?;
    if !machine.live() || !memory.services.iter().any(|n| n == "node") {
        return Err("no node is installed here: capita-host install node --profile writer".into());
    }
    // A port nobody can know beforehand, and only for pages of this
    // computer itself.
    let mut two = [0u8; 2];
    getrandom::fill(&mut two).map_err(|e| format!("no randomness: {e}"))?;
    let port = 49_152 | (u16::from_le_bytes(two) & 0x3FFF);
    let door = machine.at(DOOR);
    let text = format!(
        "[Service]\nEnvironment=\"CAPITA_NODE_KEYS=--experimental-rpc-endpoint listen-addr=127.0.0.1:{port},methods=unsafe,cors=http://localhost\"\n"
    );
    machine.write(&door, text.as_bytes(), 0o600, None)?;
    let made = again(machine).and_then(|()| ask(port, account));
    let closed = fs::remove_file(&door)
        .map_err(|e| said(&door, &e))
        .and_then(|()| again(machine));
    let made = made?;
    closed?;
    Ok(vec![
        "Register these in the app, from your own account:".into(),
        made,
        "They are for this computer only: never copy the node's folder to another one.".into(),
    ])
}

fn again(machine: &Machine) -> Result<(), String> {
    machine.systemctl(&["daemon-reload"])?;
    machine.systemctl(&["restart", "capita-node"])
}

fn ask(port: u16, account: &str) -> Result<String, String> {
    let question = json!({ "id": 1, "jsonrpc": "2.0", "method": "author_rotateKeysWithOwner", "params": [account] });
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .redirects(0)
        .build();
    let start = Instant::now();
    loop {
        if let Ok(answer) = agent
            .post(&format!("http://127.0.0.1:{port}"))
            .send_json(&question)
        {
            let answer: Value = answer.into_json().map_err(|e| e.to_string())?;
            return match answer.get("result") {
                Some(keys) if !keys.is_null() => {
                    serde_json::to_string_pretty(keys).map_err(|e| e.to_string())
                }
                _ => Err("the node gives no keys".into()),
            };
        }
        if start.elapsed() > Duration::from_secs(90) {
            return Err("the node does not answer: journalctl -u capita-node".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
