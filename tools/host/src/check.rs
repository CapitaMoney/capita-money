// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! Is all well? Every line says what is, and if it is not well, what to do.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use capita_signers::release::{Newest, NEWEST_PLACE};
use serde::Serialize;
use serde_json::{json, Value};

use crate::install::{current, unfinished, Memory};
use crate::machine::{Machine, DATA, PROGRAMS};
use crate::package::List;
use crate::services::Service;

/// How a thing stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Well.
    Ok,
    /// Works, but somebody should look.
    Look,
    /// Does not work.
    Broken,
}

/// One thing looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// How it stands.
    pub state: State,
    /// What was found.
    pub what: String,
    /// What to do about it; empty when well.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub advice: String,
}

fn finding(state: State, what: impl Into<String>, advice: impl Into<String>) -> Finding {
    Finding {
        state,
        what: what.into(),
        advice: advice.into(),
    }
}

/// Whether a node's answer is the hash of a block. Whatever else is said on
/// that port gets neither into settings nor onto the screen.
#[must_use]
pub fn is_hash(text: &str) -> bool {
    text.strip_prefix("0x")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A question to the node on this computer.
#[must_use]
pub fn ask_node(method: &str, params: &Value) -> Option<Value> {
    let question = json!({ "id": 1, "jsonrpc": "2.0", "method": method, "params": params });
    let answer: Value = agent()
        .post("http://127.0.0.1:9944")
        .send_json(question)
        .ok()?
        .into_json()
        .ok()?;
    answer.get("result").filter(|r| !r.is_null()).cloned()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .redirects(0)
        .build()
}

/// Whether a service runs and answers.
#[must_use]
pub fn runs(machine: &Machine, service: &Service) -> bool {
    if !machine.active(&service.unit()) {
        return false;
    }
    match (service.name, service.answers) {
        // Nobody to ask: what stops at once would look well in between.
        (_, None) => machine.steady(&service.unit()),
        ("node", _) => ask_node("system_health", &json!([])).is_some(),
        (_, Some(url)) => agent().get(url).call().is_ok(),
    }
}

/// Looks at everything.
///
/// # Errors
/// The kit's own memory is damaged.
pub fn all(machine: &Machine) -> Result<Vec<Finding>, String> {
    let memory = Memory::read(machine)?;
    let mut found = Vec::new();
    let Some(version) = current(machine) else {
        return Ok(vec![finding(
            State::Look,
            "nothing is installed",
            "capita-host services lists what can be hosted",
        )]);
    };
    match List::checked(&machine.at(format!("{PROGRAMS}/versions/{version}"))) {
        Ok(_) => found.push(finding(
            State::Ok,
            format!("programs of version {version} are unchanged"),
            "",
        )),
        Err(e) => found.push(finding(
            State::Broken,
            format!("programs: {e}"),
            "somebody or a failing disk changed them; install the package again on a clean system",
        )),
    }
    if let (Ok(have), Some(says)) = (
        List::read(&machine.at(format!("{PROGRAMS}/now"))),
        ask_newest(machine),
    ) {
        if says.number > have.number {
            found.push(finding(
                State::Look,
                format!(
                    "a newer version of the programs is out: number {}, here is {}",
                    says.number, have.number
                ),
                "sudo capita-host update",
            ));
        }
    }
    if memory.pending.is_some() {
        found.push(finding(
            State::Broken,
            "an update broke off halfway",
            "sudo capita-host back returns to the version before; then update again",
        ));
    }
    for service in memory.installed() {
        one(machine, service, &mut found)?;
    }
    if memory.services.iter().any(|n| n == "node") && machine.active("capita-node") {
        chain(&mut found);
    }
    computer(machine, &memory, &mut found);
    Ok(found)
}

fn one(machine: &Machine, service: &Service, found: &mut Vec<Finding>) -> Result<(), String> {
    let (name, unit) = (service.name, service.unit());
    if unfinished(machine, service)? {
        found.push(finding(
            State::Look,
            format!("{name}: waits for its settings"),
            format!(
                "replace every FILL-IN in {}, then: sudo systemctl enable --now {unit}",
                service.settings_file()
            ),
        ));
    } else if runs(machine, service) {
        let again: u32 = machine
            .property(&unit, "NRestarts")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if again > 3 {
            found.push(finding(
                State::Look,
                format!("{name}: runs, but started again {again} times"),
                format!("why: journalctl -u {unit} -n 50"),
            ));
        } else {
            found.push(finding(State::Ok, format!("{name}: runs"), ""));
        }
    } else if machine.active(&unit) {
        found.push(finding(
            State::Broken,
            if service.answers.is_some() {
                format!("{name}: started, but does not answer")
            } else {
                format!("{name}: started only just now; look again in a moment")
            },
            format!("why: journalctl -u {unit} -n 50"),
        ));
    } else {
        found.push(finding(
            State::Broken,
            format!("{name}: does not run"),
            format!(
                "start it: sudo systemctl start {unit}; why it stopped: journalctl -u {unit} -n 50"
            ),
        ));
    }
    secrets(machine, service, found);
    ports(machine, service, found);
    audience(machine, service, found);
    Ok(())
}

/// Secrets nobody else may read.
fn secrets(machine: &Machine, service: &Service, found: &mut Vec<Finding>) {
    let folder = machine.at(format!("{}/secrets", service.settings_folder()));
    let open: Vec<String> = fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| {
            e.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o077 != 0)
        })
        .map(|e| e.path().display().to_string())
        .collect();
    if !open.is_empty() {
        found.push(finding(
            State::Broken,
            format!("{}: others can read {}", service.name, open.join(", ")),
            format!("sudo chmod 600 {}", open.join(" ")),
        ));
    }
}

/// Whether a service listens to the outside where it should not.
fn ports(machine: &Machine, service: &Service, found: &mut Vec<Finding>) {
    let Some((uid, _)) = machine.ids(&service.unit()) else {
        return;
    };
    for (kind, file, listens) in [
        ("tcp", "/proc/net/tcp", "0A"),
        ("tcp", "/proc/net/tcp6", "0A"),
        ("udp", "/proc/net/udp", "07"),
        ("udp", "/proc/net/udp6", "07"),
    ] {
        if kind == "udp" && service.any_udp {
            continue;
        }
        let table = fs::read_to_string(machine.at(file)).unwrap_or_default();
        for port in listening(&table, listens, uid) {
            if !service.open.contains(&(kind, port)) {
                found.push(finding(
                    State::Look,
                    format!(
                        "{}: listens to the outside on port {port}/{kind}, which it need not",
                        service.name
                    ),
                    format!("in {}: listen on 127.0.0.1", service.settings_file()),
                ));
            }
        }
    }
}

/// Ports of `uid` in a table of /proc/net that are open to other computers.
fn listening(table: &str, state: &str, uid: u32) -> BTreeSet<u16> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let here = fields.next()?;
            let (address, port) = here.split_once(':')?;
            let now = fields.nth(1)?;
            let owner: u32 = fields.nth(3)?.parse().ok()?;
            // Little-endian words: 127.x.x.x ends in 7F, ::1 in 01000000.
            let inside = (address.len() == 8 && address.ends_with("7F"))
                || address == "00000000000000000000000001000000"
                || (address.len() == 32
                    && address.starts_with("0000000000000000FFFF0000")
                    && address.ends_with("7F"));
            (now == state && owner == uid && !inside).then(|| u16::from_str_radix(port, 16).ok())?
        })
        .collect()
}

/// Whether the service means the chain the node here keeps.
fn audience(machine: &Machine, service: &Service, found: &mut Vec<Finding>) {
    let Ok(text) = fs::read_to_string(machine.at(service.settings_file())) else {
        return;
    };
    let says = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("audience = \""))
        .and_then(|l| l.split('"').next());
    let Some(says) = says.filter(|s| s.starts_with("0x")) else {
        return;
    };
    let Some(is) = ask_first_block(machine) else {
        return;
    };
    if says != is {
        found.push(finding(
            State::Broken,
            format!("{}: means another chain than the node here", service.name),
            format!("set audience = \"{is}\" in {}", service.settings_file()),
        ));
    }
}

/// Hash of the chain's first block, as the node here says it.
#[must_use]
pub fn ask_first_block(machine: &Machine) -> Option<String> {
    if !machine.active("capita-node") {
        return None;
    }
    ask_node("chain_getBlockHash", &json!([0]))?
        .as_str()
        .filter(|h| is_hash(h))
        .map(str::to_owned)
}

/// The newest version of the programs, as the chain names it (ADR 0172): from
/// the node here, in its last block that is final. None: no node, or nobody
/// has named one.
#[must_use]
pub fn ask_newest(machine: &Machine) -> Option<Newest> {
    if !machine.active("capita-node") {
        return None;
    }
    let last = ask_node("chain_getFinalizedHead", &json!([]))?;
    let place = json!([NEWEST_PLACE, last]);
    Newest::read(ask_node("state_getStorage", &place)?.as_str()?)
}

fn number(header: &Value) -> Option<u64> {
    let text = header.get("number")?.as_str()?;
    u64::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

fn chain(found: &mut Vec<Finding>) {
    let Some(health) = ask_node("system_health", &json!([])) else {
        return;
    };
    let peers = health.get("peers").and_then(Value::as_u64).unwrap_or(0);
    let alone_is_fine = health.get("shouldHavePeers").and_then(Value::as_bool) == Some(false);
    if health.get("isSyncing").and_then(Value::as_bool) == Some(true) {
        found.push(finding(
            State::Look,
            format!("chain: catching up, {peers} other nodes in reach"),
            "wait; the first time takes minutes to hours",
        ));
    } else if peers == 0 && !alone_is_fine {
        found.push(finding(
            State::Broken,
            "chain: no other node in reach",
            "is this computer online? does the chain's file name entry points (bootNodes)?",
        ));
    }
    let newest = ask_node("chain_getHeader", &json!([]))
        .as_ref()
        .and_then(number);
    let is_final = ask_node("chain_getFinalizedHead", &json!([]))
        .and_then(|h| ask_node("chain_getHeader", &json!([h])))
        .as_ref()
        .and_then(number);
    if let (Some(newest), Some(is_final)) = (newest, is_final) {
        let behind = newest.saturating_sub(is_final);
        if behind > 100 {
            found.push(finding(
                State::Look,
                format!("chain: block {newest}, but nothing is final since block {is_final}"),
                "usually too few writers online; it recovers by itself",
            ));
        } else {
            found.push(finding(
                State::Ok,
                format!("chain: block {newest}, final up to {is_final}"),
                "",
            ));
        }
    }
}

fn computer(machine: &Machine, memory: &Memory, found: &mut Vec<Finding>) {
    if let Some((share, bytes)) = machine.free(&machine.at(DATA)) {
        let gigabytes = bytes.checked_div(1_000_000_000).unwrap_or(0);
        let (state, advice) = match (share, gigabytes) {
            (_, 0) => (
                State::Broken,
                "make room now: services stop when the disk is full",
            ),
            (0..=9, _) | (_, 1..=4) => (State::Look, "make room soon"),
            _ => (State::Ok, ""),
        };
        found.push(finding(state, format!("disk: {gigabytes} GB free"), advice));
    }
    if machine.clock_follows() == Some(false) {
        found.push(finding(State::Look, "the clock does not follow a time server", "sudo timedatectl set-ntp true; signed requests are refused when a clock is minutes off"));
    }
    let worth = memory.installed().any(|s| s.not_in_backup.is_none());
    if worth {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let days = memory
            .backup
            .map(|then| now.saturating_sub(then).checked_div(86_400).unwrap_or(0));
        match days {
            Some(days @ 0..=31) => found.push(finding(
                State::Ok,
                format!("last backup: {days} days ago"),
                "",
            )),
            Some(days) => found.push(finding(
                State::Look,
                format!("last backup: {days} days ago"),
                "sudo capita-host backup <file>, and keep the file somewhere else",
            )),
            None => found.push(finding(
                State::Look,
                "there is no backup yet",
                "sudo capita-host backup <file>, and keep the file somewhere else",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ports_open_to_others() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
            0: 0100007F:26D8 00000000:0000 0A 00000000:00000000 00:00000000 00000000   990        0 1 1\n\
            1: 00000000:767D 00000000:0000 0A 00000000:00000000 00:00000000 00000000   990        0 1 1\n\
            2: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1\n\
            3: 00000000:767E 00000000:0000 01 00000000:00000000 00:00000000 00000000   990        0 1 1\n";
        assert_eq!(listening(table, "0A", 990), BTreeSet::from([30333]));
        let six = "  sl  local_address\n\
            0: 00000000000000000000000001000000:26D8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000   990        0 1 1\n\
            1: 00000000000000000000000000000000:26D9 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000   990        0 1 1\n";
        assert_eq!(listening(six, "0A", 990), BTreeSet::from([9945]));
    }
}
