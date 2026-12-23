// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! Install, update, back, remove.
//!
//! Every version of the programs stays in a folder of its own; the link
//! `/opt/capita/now` says which one runs. An update puts the new folder
//! beside the old one, turns the link and looks whether everything runs; if
//! not, the link turns back. Settings and data are never overwritten.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::machine::{said, Machine, DATA, PROGRAMS, SETTINGS, UNITS};
use crate::package::{hash_file, hex, unpack, List};
use crate::services::{named, Service, SERVICES};

/// What must still be written into a file of settings by hand.
pub const FILL_IN: &str = "FILL-IN";
/// How long an updated computer gets to be well.
const WELL_WITHIN: Duration = Duration::from_secs(120);

/// What a member says when installing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wishes {
    /// File that describes the chain; needed for the first node.
    pub chain: Option<PathBuf>,
    /// A chain of one's own, on this computer only, to try things out.
    pub trial: bool,
    /// `full` (default), `writer` or `archive`.
    pub profile: Option<String>,
    /// Let other computers connect to the node by themselves.
    pub public: bool,
    /// Relays the mailbox is reached through.
    pub relays: Vec<String>,
    /// Domain of a relay.
    pub domain: Option<String>,
    /// Where a share holder is reached.
    pub url: Option<String>,
}

/// What the kit remembers.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Memory {
    /// Services installed here.
    pub services: Vec<String>,
    /// Whether the chain here is one's own, to try things out.
    #[serde(default)]
    pub trial: bool,
    /// Version before the current one.
    #[serde(default)]
    pub before: Option<String>,
    /// When the last backup was made (seconds since 1970).
    #[serde(default)]
    pub backup: Option<u64>,
    /// An update that has begun and not ended; still here afterwards if the
    /// power failed on the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
}

/// What it takes to undo an update that broke off.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pending {
    /// The version in use when it began.
    pub from: String,
    /// The version before that one.
    #[serde(default)]
    pub before: Option<String>,
    /// The units that ran.
    pub running: Vec<String>,
}

impl Memory {
    fn file(machine: &Machine) -> PathBuf {
        machine.at(format!("{DATA}/host.json"))
    }

    /// Reads it; nothing installed if there is none.
    ///
    /// # Errors
    /// Damaged.
    pub fn read(machine: &Machine) -> Result<Self, String> {
        let file = Self::file(machine);
        match fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(said(&file, &e)),
        }
    }

    /// Writes it.
    ///
    /// # Errors
    /// Not writable.
    pub fn write(&self, machine: &Machine) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        machine.write(&Self::file(machine), text.as_bytes(), 0o644, None)
    }

    /// The services installed here.
    pub fn installed(&self) -> impl Iterator<Item = &'static Service> + '_ {
        SERVICES
            .iter()
            .filter(|s| self.services.iter().any(|n| n == s.name))
    }
}

/// What the member should read afterwards.
pub type Notes = Vec<String>;

/// Installs `names` from the unpacked package in `from`.
///
/// # Errors
/// The package is damaged, a wish is missing or odd, the system refuses.
pub fn install(
    machine: &Machine,
    from: &Path,
    names: &[String],
    wishes: &Wishes,
) -> Result<Notes, String> {
    machine.may_change()?;
    let mut memory = Memory::read(machine)?;
    not_halfway(&memory)?;
    let chosen = chosen(names)?;
    sound(machine, &memory, &chosen, wishes)?;
    let list = List::checked(from)?;
    list.fits()?;
    let in_use = current(machine);
    if let Some(now) = &in_use {
        if now != &list.version {
            return Err(format!(
                "version {now} is installed; to change to {} use: capita-host update",
                list.version
            ));
        }
    } else {
        put_version(machine, from, &list)?;
        turn(machine, &list.version)?;
    }
    if wishes.trial {
        memory.trial = true;
    }
    for service in &chosen {
        if !memory.services.iter().any(|n| n == service.name) {
            memory.services.push(service.name.to_owned());
        }
    }
    let users: Vec<String> = memory.installed().map(Service::unit).collect();
    machine.make_users(&users)?;
    machine.folder(&machine.at(DATA), 0o755, None)?;
    machine.folder(&machine.at(SETTINGS), 0o755, None)?;
    // The node first: the others ask it which chain this is.
    let mut notes = Notes::new();
    for service in &chosen {
        prepare(machine, service, wishes, memory.trial, &mut notes)?;
        memory.write(machine)?;
        write_unit(machine, service)?;
        machine.systemctl(&["daemon-reload"])?;
        start_if_ready(machine, service, &mut notes)?;
    }
    write_daily_check(machine)?;
    Ok(notes)
}

fn chosen(names: &[String]) -> Result<Vec<&'static Service>, String> {
    if names.is_empty() {
        return Err(
            "which services? capita-host services lists them; most members want: node mailbox"
                .into(),
        );
    }
    for name in names {
        if named(name).is_none() {
            return Err(format!(
                "no service {name}; capita-host services lists them"
            ));
        }
    }
    // In the order of the table: the node comes first.
    Ok(SERVICES
        .iter()
        .filter(|s| names.iter().any(|n| n == s.name))
        .collect())
}

/// The wishes, before anything is changed. Everything that ends up in a
/// file of settings is looked at here.
fn sound(
    machine: &Machine,
    memory: &Memory,
    chosen: &[&Service],
    wishes: &Wishes,
) -> Result<(), String> {
    let wants = |name: &str| chosen.iter().any(|s| s.name == name);
    let fresh = |name: &str| {
        named(name).is_some_and(|s| wants(name) && !machine.at(s.settings_file()).exists())
    };
    if fresh("node") && wishes.chain.is_none() && !wishes.trial {
        return Err("the node needs the file that describes the chain: --chain <file>; or --trial-chain for a chain of your own to try things out".into());
    }
    if wishes.chain.is_some() && wishes.trial {
        return Err("either --chain or --trial-chain".into());
    }
    if wishes.trial && !memory.trial && !memory.services.is_empty() {
        return Err(
            "this computer already hosts services of the real chain; try things out on another one"
                .into(),
        );
    }
    if let Some(profile) = &wishes.profile {
        if !["full", "writer", "archive"].contains(&profile.as_str()) {
            return Err("--profile is full, writer or archive".into());
        }
    }
    if fresh("mailbox") && wishes.relays.is_empty() {
        return Err("the mailbox needs at least one relay: --relay https://…".into());
    }
    if fresh("relay") && wishes.domain.is_none() {
        return Err(
            "the relay needs the domain that leads to this computer: --domain relay.example.org"
                .into(),
        );
    }
    if let Some(domain) = &wishes.domain {
        let plain = domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        if !plain || !domain.contains('.') || domain.len() > 253 {
            return Err("--domain: a name like relay.example.org".into());
        }
    }
    for url in wishes.relays.iter().chain(&wishes.url) {
        let rest = url.strip_prefix("https://").unwrap_or_default();
        let plain = rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:/[]".contains(&b));
        if rest.is_empty() || !plain || url.len() > 300 {
            return Err(format!("not an https address: {url}"));
        }
    }
    Ok(())
}

/// Folders, secrets and settings of a service. What is there stays.
fn prepare(
    machine: &Machine,
    service: &Service,
    wishes: &Wishes,
    trial: bool,
    notes: &mut Notes,
) -> Result<(), String> {
    let user = service.unit();
    machine.folder(&machine.at(service.data()), 0o700, Some(&user))?;
    let folder = machine.at(service.settings_folder());
    machine.folder(&folder, 0o750, None)?;
    machine.let_read(&folder, &user)?;
    let secrets = folder.join("secrets");
    machine.folder(&secrets, 0o700, Some(&user))?;
    for name in service.seeds {
        make_seed(machine, &secrets.join(name), &user)?;
    }
    let file = machine.at(service.settings_file());
    if file.exists() {
        return Ok(());
    }
    if service.name == "node" {
        put_chain(machine, wishes, &folder.join("chain.json"))?;
    }
    if service.name == "issuer" && trial {
        make_seed(machine, &secrets.join("person-key-secret.hex"), &user)?;
    }
    if service.name == "door" && trial {
        machine.write(
            &secrets.join("merchant-authorization.txt"),
            b"Bearer secret-token:sandbox\n",
            0o600,
            Some(&user),
        )?;
    }
    if service.name == "mailbox" {
        put_texts(machine)?;
    }
    let text = fill(machine, service, wishes, trial);
    machine.write(&file, text.as_bytes(), 0o640, None)?;
    machine.let_read(&file, &user)?;
    if service.role && !trial {
        notes.push(format!("{}: this is a role the community gives. Before it works for others the chain has to list it.", service.name));
    }
    Ok(())
}

/// 32 random bytes in hexadecimal, if there is no such file yet.
fn make_seed(machine: &Machine, file: &Path, user: &str) -> Result<(), String> {
    if file.exists() {
        return Ok(());
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| format!("no randomness: {e}"))?;
    // No line end: the node takes the file for its key only at exactly
    // this length.
    machine.write(file, hex(&seed).as_bytes(), 0o600, Some(user))
}

/// The file that describes the chain: the one given, or a chain of one's own.
fn put_chain(machine: &Machine, wishes: &Wishes, to: &Path) -> Result<(), String> {
    let bytes = match &wishes.chain {
        Some(file) => fs::read(file).map_err(|e| said(file, &e))?,
        // Written down once, so that it stays the same chain when the
        // program behind it is updated.
        None => machine.run_as(
            "capita-node",
            &machine.at(format!("{PROGRAMS}/now/bin/capita-node")),
            &["export-chain-spec", "--chain", "dev", "--raw"],
        )?,
    };
    let spec: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("the chain's file: {e}"))?;
    if spec.get("genesis").is_none() || spec.get("id").is_none() {
        return Err("this file does not describe a chain".into());
    }
    machine.write(to, &bytes, 0o644, None)
}

/// The app's texts, for the mailbox. They go into the mailbox's own folder,
/// so its own user puts them there: whatever a mailbox gone bad has laid
/// into that folder, root does not walk into it.
fn put_texts(machine: &Machine) -> Result<(), String> {
    let Some(mailbox) = named("mailbox") else {
        return Ok(());
    };
    let from = machine.at(format!("{PROGRAMS}/now/content"));
    let to = machine.at(format!("{}/content", mailbox.data()));
    if !from.is_dir() {
        return Err("the package brings no texts".into());
    }
    let done = if machine.live() {
        let program = machine.at(format!("{PROGRAMS}/now/capita-host"));
        let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
        machine
            .run_as(&mailbox.unit(), &program, &["texts", &from, &to])
            .map(|_| ())
    } else {
        copy_texts(&from, &to)
    };
    // Something odd in the mailbox's folder must not hold up an update, nor
    // the way back; the mailbox also gets texts from other hosts.
    if let Err(why) = done {
        eprintln!("the app's texts were not renewed: {why}");
    }
    Ok(())
}

/// Copies the texts of a package to `to`, unless something newer lies there
/// already (the mailbox copies newer ones from other hosts).
///
/// # Errors
/// Not readable or not writable.
pub fn copy_texts(from: &Path, to: &Path) -> Result<(), String> {
    // Only its own files, whoever calls this.
    let machine = Machine::in_folder(PathBuf::from("/"));
    machine.folder(to, 0o700, None)?;
    let number = |file: &Path| -> Option<u64> {
        let outer: serde_json::Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        let inner: serde_json::Value =
            serde_json::from_str(outer.get("manifest")?.as_str()?).ok()?;
        inner.get("version")?.as_u64()
    };
    let mut names: Vec<PathBuf> = fs::read_dir(from)
        .map_err(|e| said(from, &e))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    // Pages before the lists that name them.
    names.sort_by_key(|p| p.extension().is_some());
    for file in names {
        let there = to.join(file.file_name().unwrap_or_default());
        let newer = if file.extension().is_some() {
            number(&file) > number(&there)
        } else {
            !there.exists()
        };
        if newer {
            let bytes = fs::read(&file).map_err(|e| said(&file, &e))?;
            machine.write(&there, &bytes, 0o600, None)?;
        }
    }
    Ok(())
}

/// The first settings of a service, from its template.
fn fill(machine: &Machine, service: &Service, wishes: &Wishes, trial: bool) -> String {
    let rules = if trial { "dev-fast.toml" } else { "alpha.toml" };
    let relays: Vec<String> = wishes.relays.iter().map(|r| format!("\"{r}\"")).collect();
    let person_key = if trial {
        "/etc/capita/issuer/secrets/person-key-secret.hex"
    } else {
        FILL_IN
    };
    let mut text = service
        .settings
        .1
        .replace("@RULES@", &format!("{PROGRAMS}/now/rules/{rules}"))
        .replace("@RELAYS@", &relays.join(", "))
        .replace("@DOMAIN@", wishes.domain.as_deref().unwrap_or(FILL_IN))
        .replace("@URL@", wishes.url.as_deref().unwrap_or(FILL_IN))
        .replace("@PERSON_KEY@", person_key)
        .replace("@TRIAL@", if trial { "true" } else { "false" })
        .replace("@NUMBER@", if trial { "0" } else { FILL_IN })
        .replace("@FLAGS@", &node_flags(wishes, trial));
    if text.contains("@AUDIENCE@") {
        let first = first_block(machine).unwrap_or_else(|| FILL_IN.to_owned());
        text = text.replace("@AUDIENCE@", &first);
    }
    text
}

fn node_flags(wishes: &Wishes, trial: bool) -> String {
    let mut flags = vec![
        "--chain /etc/capita/node/chain.json".to_owned(),
        "--base-path /var/lib/capita/node".to_owned(),
        "--node-key-file /etc/capita/node/secrets/network-key.hex".to_owned(),
        "--no-telemetry --no-prometheus".to_owned(),
        "--experimental-rpc-endpoint listen-addr=127.0.0.1:9944,methods=safe".to_owned(),
    ];
    let profile = wishes.profile.as_deref().unwrap_or("full");
    if trial {
        flags.push("--alice --force-authoring".into());
    } else {
        flags.push(format!("--profile {profile}"));
    }
    if trial || !wishes.public {
        // It finds others by itself and nobody has to reach it.
        flags.push("--listen-addr /ip4/127.0.0.1/tcp/30333 --no-mdns".into());
    }
    flags.join(" ")
}

/// Hash of the chain's first block, asked of the node here. A node that just
/// started gets a moment.
fn first_block(machine: &Machine) -> Option<String> {
    if !machine.live() {
        return None;
    }
    let until = Instant::now().checked_add(Duration::from_secs(90))?;
    loop {
        if let Some(hash) = crate::check::ask_first_block(machine) {
            return Some(hash);
        }
        if Instant::now() >= until || !machine.active("capita-node") {
            return None;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn write_unit(machine: &Machine, service: &Service) -> Result<(), String> {
    let file = machine.at(format!("{UNITS}/{}.service", service.unit()));
    machine.write(&file, service.unit_text().as_bytes(), 0o644, None)
}

/// Looks once a day whether all is well; `systemctl --failed` shows it.
fn write_daily_check(machine: &Machine) -> Result<(), String> {
    let service = format!(
        "# Written by capita-host.\n[Unit]\nDescription=Capita Money: daily look whether the services are well\n\n\
         [Service]\nType=oneshot\nExecStart={PROGRAMS}/now/capita-host check\n\
         ProtectSystem=strict\nProtectHome=yes\nPrivateTmp=yes\nNoNewPrivileges=yes\nCapabilityBoundingSet=CAP_DAC_READ_SEARCH CAP_SYS_PTRACE\n"
    );
    let timer = "# Written by capita-host.\n[Unit]\nDescription=Capita Money: daily look whether the services are well\n\n\
                 [Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n";
    machine.write(
        &machine.at(format!("{UNITS}/capita-check.service")),
        service.as_bytes(),
        0o644,
        None,
    )?;
    machine.write(
        &machine.at(format!("{UNITS}/capita-check.timer")),
        timer.as_bytes(),
        0o644,
        None,
    )?;
    machine.systemctl(&["daemon-reload"])?;
    machine.systemctl(&["enable", "--now", "capita-check.timer"])
}

/// Whether something in its settings waits for a hand.
///
/// # Errors
/// Not readable.
pub fn unfinished(machine: &Machine, service: &Service) -> Result<bool, String> {
    let file = machine.at(service.settings_file());
    let text = fs::read_to_string(&file).map_err(|e| said(&file, &e))?;
    let waits = |line: &str| !line.trim_start().starts_with('#') && line.contains(FILL_IN);
    Ok(text.lines().any(waits))
}

fn start_if_ready(machine: &Machine, service: &Service, notes: &mut Notes) -> Result<(), String> {
    let unit = service.unit();
    if unfinished(machine, service)? {
        notes.push(format!(
            "{}: not started yet. Replace every {FILL_IN} in {}, then: sudo systemctl enable --now {unit}",
            service.name,
            service.settings_file()
        ));
        return Ok(());
    }
    machine.systemctl(&["enable", "--now", &unit])
}

/// The version in use.
#[must_use]
pub fn current(machine: &Machine) -> Option<String> {
    let link = fs::read_link(machine.at(format!("{PROGRAMS}/now"))).ok()?;
    Some(link.file_name()?.to_str()?.to_owned())
}

fn version_folder(machine: &Machine, version: &str) -> PathBuf {
    machine.at(format!("{PROGRAMS}/versions/{version}"))
}

/// Copies a checked package to its place. The copy is checked again: it is
/// what will run.
fn put_version(machine: &Machine, from: &Path, list: &List) -> Result<(), String> {
    let to = version_folder(machine, &list.version);
    let new = version_folder(machine, &format!(".new-{}", list.version));
    let _ = fs::remove_dir_all(&new);
    machine.folder(&machine.at(format!("{PROGRAMS}/versions")), 0o755, None)?;
    machine.folder(&new, 0o755, None)?;
    for name in list
        .files
        .keys()
        .map(String::as_str)
        .chain(["package.json"])
    {
        let (source, target) = (from.join(name), new.join(name));
        let bytes = fs::read(&source).map_err(|e| said(&source, &e))?;
        if let Some(folder) = Path::new(name).parent() {
            let mut below = new.clone();
            for part in folder.components() {
                below.push(part);
                machine.folder(&below, 0o755, None)?;
            }
        }
        let runs = ["capita-host", "capita-holder"].contains(&name) || name.starts_with("bin/");
        machine.write(&target, &bytes, if runs { 0o755 } else { 0o644 }, None)?;
    }
    let copied = List::checked(&new)?;
    if copied.files != list.files {
        return Err("the package changed while it was copied".into());
    }
    if to.exists() {
        fs::remove_dir_all(&to).map_err(|e| said(&to, &e))?;
    }
    fs::rename(&new, &to).map_err(|e| said(&to, &e))
}

/// Turns the link `now` to a version, in one step.
fn turn(machine: &Machine, version: &str) -> Result<(), String> {
    let link = machine.at(format!("{PROGRAMS}/now"));
    let beside = machine.at(format!("{PROGRAMS}/now.new"));
    let _ = fs::remove_file(&beside);
    std::os::unix::fs::symlink(format!("versions/{version}"), &beside)
        .map_err(|e| said(&beside, &e))?;
    fs::rename(&beside, &link).map_err(|e| said(&link, &e))?;
    // The command itself, on everybody's path.
    let command = machine.at("/usr/local/bin/capita-host");
    if fs::symlink_metadata(&command).is_err() {
        if let Some(folder) = command.parent() {
            fs::create_dir_all(folder).map_err(|e| said(folder, &e))?;
        }
        std::os::unix::fs::symlink(format!("{PROGRAMS}/now/capita-host"), &command)
            .map_err(|e| said(&command, &e))?;
    }
    Ok(())
}

/// Updates to the package in the file `archive`, whose SHA-256 the member
/// read where the project publishes it. Goes back by itself if the services
/// are not well afterwards.
///
/// # Errors
/// Another hash, an older version, damaged; or the new version did not run.
pub fn update(machine: &Machine, archive: &Path, expected: &str) -> Result<Notes, String> {
    machine.may_change()?;
    let Some(old) = current(machine) else {
        return Err("nothing is installed yet: capita-host install".into());
    };
    not_halfway(&Memory::read(machine)?)?;
    // A copy nobody else can change is what is looked at and unpacked.
    let work = machine.at(format!("{PROGRAMS}/versions/.work"));
    let _ = fs::remove_dir_all(&work);
    machine.folder(&work, 0o700, None)?;
    let done = update_from(machine, archive, expected, &old, &work);
    let _ = fs::remove_dir_all(&work);
    done
}

fn update_from(
    machine: &Machine,
    archive: &Path,
    expected: &str,
    old: &str,
    work: &Path,
) -> Result<Notes, String> {
    let copy = work.join("package.tar.gz");
    fs::copy(archive, &copy).map_err(|e| said(archive, &e))?;
    let is = hash_file(&copy)?;
    if is != expected.trim().to_ascii_lowercase() {
        return Err(format!(
            "this file has the hash {is}, not the one you gave: do not use it"
        ));
    }
    let inside = work.join("unpacked");
    machine.folder(&inside, 0o700, None)?;
    let folder = unpack(&copy, &inside)?;
    let list = List::checked(&folder)?;
    list.fits()?;
    let have = List::read(&version_folder(machine, old))?;
    if list.version == have.version {
        return Err(format!("version {} is already in use", have.version));
    }
    if list.number < have.number {
        return Err(format!(
            "{} is older than {}; to return to the version before: capita-host back",
            list.version, have.version
        ));
    }
    put_version(machine, &folder, &list)?;
    let mut memory = Memory::read(machine)?;
    let were_well = well(machine)?;
    // Written down before anything stops: whatever happens now, the way
    // back is known.
    memory.pending = Some(Pending {
        from: old.to_owned(),
        before: memory.before.take(),
        running: wanted(machine, &memory),
    });
    memory.before = Some(old.to_owned());
    memory.write(machine)?;
    let running = memory.pending.as_ref().map_or(&[][..], |p| &p.running);
    let went = switch(machine, &list.version, running).and_then(|()| {
        match unwell(machine, &were_well).as_slice() {
            [] => Ok(()),
            names => Err(format!("{} did not run", names.join(", "))),
        }
    });
    if let Err(why) = went {
        undo(machine, &mut memory)?;
        return Err(format!(
            "{why} with {}; {old} is back in use. What happened: journalctl -u 'capita-*' -n 100",
            list.version
        ));
    }
    memory.pending = None;
    memory.write(machine)?;
    forget_others(machine, &[&list.version, old])?;
    Ok(vec![format!(
        "now {}; the version before stays: capita-host back",
        list.version
    )])
}

/// The units somebody wants to run.
fn wanted(machine: &Machine, memory: &Memory) -> Vec<String> {
    memory
        .installed()
        .map(Service::unit)
        .filter(|u| machine.wanted(u))
        .collect()
}

fn not_halfway(memory: &Memory) -> Result<(), String> {
    match memory.pending {
        None => Ok(()),
        Some(_) => Err("an update broke off halfway; first: capita-host back".into()),
    }
}

/// Returns to where an update began.
fn undo(machine: &Machine, memory: &mut Memory) -> Result<(), String> {
    let Some(pending) = memory.pending.clone() else {
        return Ok(());
    };
    switch(machine, &pending.from, &pending.running)
        .map_err(|e| format!("{e}; going back failed too: capita-host back tries it again"))?;
    memory.before = pending.before;
    memory.pending = None;
    memory.write(machine)
}

/// Returns to the version before; after an update that broke off, to the
/// one it began with.
///
/// # Errors
/// There is none.
pub fn back(machine: &Machine) -> Result<Notes, String> {
    machine.may_change()?;
    let mut memory = Memory::read(machine)?;
    if let Some(from) = memory.pending.as_ref().map(|p| p.from.clone()) {
        List::checked(&version_folder(machine, &from))?;
        undo(machine, &mut memory)?;
        return Ok(vec![format!("the update is undone: now {from}")]);
    }
    let old = current(machine).ok_or("nothing is installed")?;
    let before = memory
        .before
        .clone()
        .ok_or("there is no version before this one")?;
    List::checked(&version_folder(machine, &before))?;
    switch(machine, &before, &wanted(machine, &memory))?;
    memory.before = Some(old);
    memory.write(machine)?;
    Ok(vec![format!("now {before}")])
}

/// Stops the services, turns the link, lets the version now in use write its
/// own units, starts those of `running`.
fn switch(machine: &Machine, version: &str, running: &[String]) -> Result<(), String> {
    let memory = Memory::read(machine)?;
    let units: Vec<String> = memory.installed().map(Service::unit).collect();
    let mut stop = vec!["stop"];
    stop.extend(units.iter().map(String::as_str));
    machine.systemctl(&stop)?;
    turn(machine, version)?;
    if machine.live() {
        machine.run_own(
            &machine.at(format!("{PROGRAMS}/now/capita-host")),
            &["units"],
        )?;
    } else {
        units_again(machine)?;
    }
    if !running.is_empty() {
        let mut start = vec!["start"];
        start.extend(running.iter().map(String::as_str));
        machine.systemctl(&start)?;
    }
    Ok(())
}

/// Writes the units of all installed services as this version wants them,
/// and brings its texts. Called by [`switch`] in the version it turned to.
///
/// # Errors
/// Not writable.
pub fn units_again(machine: &Machine) -> Result<(), String> {
    machine.may_change()?;
    let memory = Memory::read(machine)?;
    for service in memory.installed() {
        write_unit(machine, service)?;
        if service.name == "mailbox" {
            put_texts(machine)?;
        }
    }
    machine.systemctl(&["daemon-reload"])
}

/// The services that run and answer.
fn well(machine: &Machine) -> Result<Vec<&'static Service>, String> {
    let memory = Memory::read(machine)?;
    Ok(memory
        .installed()
        .filter(|s| crate::check::runs(machine, s))
        .collect())
}

/// Those that were well and are not so again within the time given, or not
/// still so a little later. One that was unwell before does not keep the
/// others from going on.
fn unwell<'a>(machine: &Machine, before: &[&'a Service]) -> Vec<&'a str> {
    if !machine.live() || before.is_empty() {
        return Vec::new();
    }
    let start = Instant::now();
    let mut good = 0u32;
    let mut missing = Vec::new();
    while start.elapsed() < WELL_WITHIN {
        std::thread::sleep(Duration::from_secs(4));
        let now: Vec<&str> = before
            .iter()
            .filter(|s| !crate::check::runs(machine, s))
            .map(|s| s.name)
            .collect();
        if now.is_empty() {
            good = good.saturating_add(1);
            if good >= 4 {
                return now;
            }
        } else {
            good = 0;
            missing = now;
        }
    }
    if missing.is_empty() {
        // All came, but too late to be watched for a while.
        missing = before.iter().map(|s| s.name).collect();
    }
    missing
}

fn forget_others(machine: &Machine, keep: &[&str]) -> Result<(), String> {
    let folder = machine.at(format!("{PROGRAMS}/versions"));
    for entry in fs::read_dir(&folder).map_err(|e| said(&folder, &e))? {
        let entry = entry.map_err(|e| said(&folder, &e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !keep.contains(&name.as_str()) && name != ".work" {
            fs::remove_dir_all(entry.path()).map_err(|e| said(&entry.path(), &e))?;
        }
    }
    Ok(())
}

/// Removes services. Settings, secrets and data stay unless `with_data`.
///
/// # Errors
/// Not installed, or the system refuses.
pub fn remove(machine: &Machine, names: &[String], with_data: bool) -> Result<Notes, String> {
    machine.may_change()?;
    let mut memory = Memory::read(machine)?;
    let mut notes = Notes::new();
    for service in chosen(names)? {
        let unit = service.unit();
        let file = machine.at(format!("{UNITS}/{unit}.service"));
        if file.exists() {
            machine.systemctl(&["disable", "--now", &unit])?;
            fs::remove_file(&file).map_err(|e| said(&file, &e))?;
        } else if !with_data {
            return Err(format!("{} is not installed", service.name));
        }
        memory.services.retain(|n| n != service.name);
        let kept = [service.settings_folder(), service.data()];
        for folder in kept.iter().map(|f| machine.at(f)).filter(|f| f.exists()) {
            if with_data {
                fs::remove_dir_all(&folder).map_err(|e| said(&folder, &e))?;
            } else {
                notes.push(format!("kept: {}", folder.display()));
            }
        }
        if with_data {
            crate::backup::forget_kept(machine, service)?;
        }
    }
    if memory.services.is_empty() {
        machine.systemctl(&["disable", "--now", "capita-check.timer"])?;
        for name in ["capita-check.timer", "capita-check.service"] {
            let _ = fs::remove_file(machine.at(format!("{UNITS}/{name}")));
        }
        let _ = fs::remove_file(machine.at("/usr/local/bin/capita-host"));
        let programs = machine.at(PROGRAMS);
        if programs.exists() {
            fs::remove_dir_all(&programs).map_err(|e| said(&programs, &e))?;
        }
        memory.before = None;
        memory.trial = memory.trial && !with_data;
        notes.push("no service is left; the programs are gone too".into());
    }
    memory.write(machine)?;
    machine.systemctl(&["daemon-reload"])?;
    Ok(notes)
}
