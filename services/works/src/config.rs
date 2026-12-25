// SPDX-License-Identifier: AGPL-3.0-only
//! The configuration file. Rule values are not set here: they come from the
//! rules file.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use capita_core::types::Timestamp;
use capita_rulefile::RuleSet;
use capita_safe::forbidden::{Forbidden, HashList, NoList};
use serde::Deserialize;

use crate::chain::Node;
use crate::check::{Checker, Settings};
use crate::outside::{AcoustId, Outside};
use crate::reader::{Apart, Wanted, TIME};
use crate::store::Store;
use crate::unhex_n;

/// How AcoustID is asked, if the rules name it
/// (`safety.outside_sound = "acoustid"`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcoustIdConfig {
    /// Another address than the usual one, for tests.
    #[serde(default)]
    pub url: Option<String>,
    /// The file with the key of the program.
    pub client_key_file: PathBuf,
    /// The file with the key of whoever runs the service; AcoustID asks for
    /// it from 2027 on.
    #[serde(default)]
    pub user_key_file: Option<PathBuf>,
}

/// The configuration file. Paths in it count from its folder.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Address and port to listen on.
    pub listen: String,
    /// The rules file.
    pub rules: PathBuf,
    /// The file the prints are kept in.
    pub store: PathBuf,
    /// The hash of the first block of the chain, hexadecimal.
    pub audience: String,
    /// The number of this service on the ledger's list.
    pub service: u32,
    /// The Ed25519 secret it signs with: a file, 32 bytes in hexadecimal.
    pub signing_seed_file: PathBuf,
    /// JSON-RPC address of a node.
    pub rpc_url: String,
    /// The list of forbidden files, if the rules name one
    /// (`safety.forbidden_list = "sha256"`): a hash of 64 hexadecimal signs
    /// a line.
    #[serde(default)]
    pub forbidden: Option<PathBuf>,
    /// The way to AcoustID.
    #[serde(default)]
    pub acoustid: Option<AcoustIdConfig>,
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn now() -> Timestamp {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Timestamp::from_secs(since.map_or(0, |d| d.as_secs()))
}

impl Config {
    /// Reads a configuration file.
    ///
    /// # Errors
    /// If it cannot be read.
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut config: Self =
            toml::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(dir) = path.parent() {
            for file in
                [
                    &mut config.rules,
                    &mut config.store,
                    &mut config.signing_seed_file,
                ]
                .into_iter()
                .chain(&mut config.forbidden)
                .chain(config.acoustid.iter_mut().flat_map(|a| {
                    std::iter::once(&mut a.client_key_file).chain(&mut a.user_key_file)
                }))
            {
                *file = dir.join(&*file);
            }
        }
        Ok(config)
    }

    /// The list the rules ask for. A service that should have one and has
    /// none does not start: nobody would notice.
    fn list(&self, set: &RuleSet) -> Result<Box<dyn Forbidden + Send + Sync>, String> {
        match (set.safety.forbidden_list.value.as_str(), &self.forbidden) {
            ("none", None) => Ok(Box::new(NoList)),
            ("sha256", Some(path)) => {
                let list = HashList::read(&read(path)?)
                    .map_err(|line| format!("{}: line {line} is no hash", path.display()))?;
                if list.is_empty() {
                    return Err(format!("{}: the list is empty", path.display()));
                }
                Ok(Box::new(list))
            }
            ("sha256", None) => Err("the rules ask for a list: forbidden = \"file\"".into()),
            (name, _) => Err(format!(
                "a list of forbidden files is given, but safety.forbidden_list is {name}"
            )),
        }
    }

    /// The collections of others the rules ask for. As with the list:
    /// whoever should ask and cannot does not start.
    fn outside(&self, set: &RuleSet) -> Result<Vec<Box<dyn Outside + Send + Sync>>, String> {
        let safety = &set.safety;
        match (safety.outside_sound.value.as_str(), &self.acoustid) {
            ("none", None) => Ok(Vec::new()),
            ("acoustid", Some(way)) => {
                let key = |path: &PathBuf| Ok::<_, String>(read(path)?.trim().to_owned());
                let asked = AcoustId::new(
                    way.url.as_deref().unwrap_or(AcoustId::URL),
                    key(&way.client_key_file)?,
                    way.user_key_file.as_ref().map(key).transpose()?,
                    safety.outside_alike.value.0,
                    safety.outside_per_second.value,
                )?;
                Ok(vec![Box::new(asked)])
            }
            ("acoustid", None) => Err("the rules ask AcoustID: [acoustid] is missing".into()),
            (name, _) => Err(format!(
                "[acoustid] is given, but safety.outside_sound is {name}"
            )),
        }
    }

    /// The service it describes.
    ///
    /// # Errors
    /// If a file is missing or a value makes no sense.
    pub fn checker(&self) -> Result<Checker<Node, Apart>, String> {
        let set = RuleSet::from_toml(&read(&self.rules)?)
            .map_err(|e| format!("{}: {e}", self.rules.display()))?;
        let settings = Settings {
            audience: unhex_n(&self.audience).ok_or("audience: 32 bytes in hexadecimal")?,
            service: self.service,
            rules: set.goods.params().map_err(|e| e.to_string())?,
            forbidden: self.list(&set)?,
            outside: self.outside(&set)?,
        };
        let seed = unhex_n(&read(&self.signing_seed_file)?)
            .ok_or("signing_seed_file: exactly 32 bytes in hexadecimal")?;
        let reader = Apart {
            program: std::env::current_exe().map_err(|e| e.to_string())?,
            time: TIME,
            wanted: Wanted {
                checked: set.safety.check_works.value,
                sound: !settings.outside.is_empty(),
            },
        };
        Ok(Checker::new(
            settings,
            &seed,
            Node::new(&self.rpc_url),
            reader,
            Store::open(&self.store)?,
            now,
        ))
    }
}
