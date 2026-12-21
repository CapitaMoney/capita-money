// Capita Money – node of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! Node profiles (ADR 0033 layers 2–4, ADR 0049): one word instead of the
//! flags each kind of node needs. `--profile full|writer|archive` adds the
//! profile's flags to the command line – only those the operator did not
//! give, so any flag can still be set by hand. `docs/node-profiles.md`.

use std::ffi::OsString;

/// What a node is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Profile {
    /// Checks every block, keeps only the last 256 blocks and states, starts
    /// by warp sync: a desktop or an always-on box (layer 2).
    Full,
    /// A full node that writes blocks once its person registered it
    /// (`writers.join`; layer 3).
    Writer,
    /// Keeps the whole history: for new nodes, audits and statistics
    /// (layer 4).
    Archive,
}

/// Where every profile listens: peers over TCP on 30333, light clients in
/// browsers and apps over WebSocket on 30334 (ADR 0033 stage 2).
const LISTEN: [&str; 4] = [
    "/ip4/0.0.0.0/tcp/30333",
    "/ip6/::/tcp/30333",
    "/ip4/0.0.0.0/tcp/30334/ws",
    "/ip6/::/tcp/30334/ws",
];

impl Profile {
    /// The profile's flags: each with the names that set it by hand and
    /// the arguments the profile puts in when none of them is given.
    fn flags(self) -> Vec<(&'static [&'static str], Vec<&'static str>)> {
        let listen: Vec<&str> = LISTEN
            .iter()
            .flat_map(|addr| ["--listen-addr", addr])
            .collect();
        let pruned: Vec<(&'static [&'static str], Vec<&'static str>)> = vec![
            (
                &["--state-pruning", "--pruning"],
                vec!["--state-pruning", "256"],
            ),
            (&["--blocks-pruning"], vec!["--blocks-pruning", "256"]),
            (&["--sync"], vec!["--sync", "warp"]),
            (&["--listen-addr"], listen.clone()),
        ];
        match self {
            Profile::Full => pruned,
            Profile::Writer => {
                let mut flags = pruned;
                flags.push((&["--validator"], vec!["--validator"]));
                flags
            }
            Profile::Archive => vec![
                (
                    &["--state-pruning", "--pruning"],
                    vec!["--state-pruning", "archive"],
                ),
                (&["--blocks-pruning"], vec!["--blocks-pruning", "archive"]),
                (&["--listen-addr"], listen),
            ],
        }
    }
}

/// The profile named on the command line, if any.
fn profile_of(args: &[OsString]) -> Option<Profile> {
    use clap::ValueEnum as _;
    let mut args = args.iter().filter_map(|arg| arg.to_str());
    while let Some(arg) = args.next() {
        let value = match arg.strip_prefix("--profile") {
            Some("") => args.next(),
            Some(rest) => rest.strip_prefix('='),
            None => continue,
        };
        return value.and_then(|value| Profile::from_str(value, true).ok());
    }
    None
}

/// Whether the operator gave one of `names` (`--name value` or
/// `--name=value`).
fn given(args: &[OsString], names: &[&str]) -> bool {
    args.iter().filter_map(|arg| arg.to_str()).any(|arg| {
        names.iter().any(|name| {
            arg == *name
                || arg
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('='))
        })
    })
}

/// The command line with the profile's flags the operator did not give,
/// right after the program's name. Without `--profile` (or with an unknown
/// one, which the parser then refuses) unchanged.
pub fn expand(args: Vec<OsString>) -> Vec<OsString> {
    let Some(profile) = profile_of(&args) else {
        return args;
    };
    let extra: Vec<OsString> = profile
        .flags()
        .into_iter()
        .filter(|(names, _)| !given(&args, names))
        .flat_map(|(_, values)| values)
        .map(OsString::from)
        .collect();
    let mut args = args.into_iter();
    args.next().into_iter().chain(extra).chain(args).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn expanded(args: &[&str]) -> Vec<String> {
        expand(line(args))
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    #[test]
    fn without_a_profile_the_line_stays() {
        assert_eq!(
            expanded(&["capita-node", "--dev"]),
            vec!["capita-node", "--dev"]
        );
    }

    #[test]
    fn a_full_node_is_pruned_and_starts_by_warp_sync() {
        let args = expanded(&["capita-node", "--profile", "full", "--chain", "spec.json"]);
        let joined = args.join(" ");
        assert!(joined.starts_with("capita-node --state-pruning 256 --blocks-pruning 256 --sync warp --listen-addr /ip4/0.0.0.0/tcp/30333"));
        assert!(joined.contains("--listen-addr /ip4/0.0.0.0/tcp/30334/ws"));
        assert!(joined.ends_with("--profile full --chain spec.json"));
        assert!(!joined.contains("--validator"));
    }

    #[test]
    fn a_writer_is_a_full_node_that_writes() {
        let joined = expanded(&["capita-node", "--profile=writer"]).join(" ");
        assert!(joined.contains("--sync warp"));
        assert!(joined.contains("--validator"));
    }

    #[test]
    fn an_archive_keeps_everything_and_syncs_in_full() {
        let joined = expanded(&["capita-node", "--profile", "archive"]).join(" ");
        assert!(joined.contains("--state-pruning archive --blocks-pruning archive"));
        assert!(!joined.contains("--sync"));
    }

    #[test]
    fn flags_given_by_hand_win() {
        let args = expanded(&[
            "capita-node",
            "--profile",
            "full",
            "--pruning=1000",
            "--listen-addr",
            "/ip4/127.0.0.1/tcp/4000",
        ]);
        assert_eq!(args.iter().filter(|a| a.contains("pruning")).count(), 2);
        assert!(args.contains(&"--blocks-pruning".to_string()));
        assert!(!args.iter().any(|a| a.contains("30333")));
        // a name that only starts like a flag is another flag
        assert!(!given(&line(&["--sync-x"]), &["--sync"]));
    }

    #[test]
    fn an_unknown_profile_is_left_to_the_parser() {
        assert_eq!(
            expanded(&["capita-node", "--profile", "phone"]),
            vec!["capita-node", "--profile", "phone"]
        );
    }
}
