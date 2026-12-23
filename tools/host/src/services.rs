// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! What can be hosted: one row per service, and the system unit made of it.

use crate::machine::{DATA, PROGRAMS, SETTINGS};

/// One service.
#[derive(Debug)]
pub struct Service {
    /// Its short name: `capita-<name>` is its unit and its user.
    pub name: &'static str,
    /// What it is good for, for whoever wonders whether to run it.
    pub about: &'static str,
    /// Its program in the package.
    pub binary: &'static str,
    /// What follows the program's name.
    pub arguments: &'static str,
    /// Its settings: file name and first content.
    pub settings: (&'static str, &'static str),
    /// Secrets made once, 32 random bytes each, in its `secrets` folder.
    pub seeds: &'static [&'static str],
    /// Address on this computer that answers when it is well.
    pub answers: Option<&'static str>,
    /// Ports others must reach.
    pub open: &'static [(&'static str, u16)],
    /// Whether it takes UDP ports as they come, to find direct paths.
    pub any_udp: bool,
    /// Whether it makes programs while it runs (WebAssembly).
    pub compiles: bool,
    /// Memory at which systemd slows it down.
    pub memory: &'static str,
    /// What a backup leaves out, and why.
    pub not_in_backup: Option<&'static str>,
    /// Whether anybody may run it, or the community gives the role.
    pub role: bool,
}

/// Everything that can be hosted.
pub const SERVICES: &[Service] = &[
    Service {
        name: "node",
        about: "keeps and checks the chain; every node makes the network harder to stop",
        binary: "capita-node",
        arguments: "$CAPITA_NODE_FLAGS $CAPITA_NODE_KEYS",
        settings: ("node.env", include_str!("../../../hosting/config/node.env")),
        // Its name in the network. The node makes none by itself: one
        // that writes blocks must keep its address.
        seeds: &["network-key.hex"],
        answers: Some("http://127.0.0.1:9944"),
        open: &[("tcp", 30333), ("tcp", 30334)],
        any_udp: true,
        compiles: true,
        memory: "3G",
        not_in_backup: Some("the chain comes back from the other nodes; a writer makes new keys – the same keys on two computers would sign twice"),
        role: false,
    },
    Service {
        name: "mailbox",
        about: "keeps sealed letters for devices that are off, and the texts of the app for everybody",
        binary: "capita-chat-mailbox",
        arguments: "/etc/capita/mailbox/mailbox.toml",
        settings: ("mailbox.toml", include_str!("../../../hosting/config/mailbox.toml")),
        seeds: &["mailbox-key.hex"],
        answers: None,
        open: &[("udp", 7843)],
        any_udp: true,
        compiles: false,
        memory: "512M",
        not_in_backup: None,
        role: false,
    },
    Service {
        name: "relay",
        about: "connects devices that cannot reach each other directly; needs a domain and open ports",
        binary: "capita-chat-relay",
        arguments: "/etc/capita/relay/relay.toml",
        settings: ("relay.toml", include_str!("../../../hosting/config/relay.toml")),
        seeds: &[],
        answers: Some("http://127.0.0.1:3340/generate_204"),
        open: &[("tcp", 3443), ("udp", 7842), ("udp", 3478)],
        any_udp: false,
        compiles: false,
        memory: "512M",
        not_in_backup: None,
        role: false,
    },
    Service {
        name: "issuer",
        about: "identity service: checks who somebody is",
        binary: "capita-issuer",
        arguments: "/etc/capita/issuer/issuer.toml",
        settings: ("issuer.toml", include_str!("../../../hosting/config/issuer.toml")),
        seeds: &["signing-seed.hex"],
        answers: Some("http://127.0.0.1:8787/v1/info"),
        open: &[],
        any_udp: false,
        compiles: false,
        memory: "1G",
        not_in_backup: None,
        role: true,
    },
    Service {
        name: "door",
        about: "euro door: sells Capita for euros",
        binary: "capita-door",
        arguments: "/etc/capita/door/door.toml",
        settings: ("door.toml", include_str!("../../../hosting/config/door.toml")),
        seeds: &["door-seed.hex"],
        answers: Some("http://127.0.0.1:8790/v1/info"),
        open: &[],
        any_udp: false,
        compiles: false,
        memory: "512M",
        not_in_backup: None,
        role: true,
    },
    Service {
        name: "keyshare",
        about: "share holder: keeps one share of the secret behind the person keys",
        binary: "capita-keyshare",
        arguments: "serve /etc/capita/keyshare/keyshare.toml",
        settings: ("keyshare.toml", include_str!("../../../hosting/config/keyshare.toml")),
        seeds: &["holder.seed"],
        answers: Some("http://127.0.0.1:9101/v1/info"),
        open: &[],
        any_udp: false,
        compiles: false,
        memory: "256M",
        not_in_backup: Some("a share is never copied; a lost one is replaced by a new ceremony of the holders"),
        role: true,
    },
    Service {
        name: "works",
        about: "copyright check: compares works people offer",
        binary: "capita-works",
        arguments: "/etc/capita/works/works.toml",
        settings: ("works.toml", include_str!("../../../hosting/config/works.toml")),
        seeds: &["works-seed.hex"],
        answers: Some("http://127.0.0.1:8795/v1/info"),
        open: &[],
        any_udp: false,
        compiles: false,
        memory: "1G",
        not_in_backup: None,
        role: true,
    },
];

/// The service of this name.
#[must_use]
pub fn named(name: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.name == name)
}

impl Service {
    /// Name of its unit, without `.service`, and of its user.
    #[must_use]
    pub fn unit(&self) -> String {
        format!("capita-{}", self.name)
    }

    /// Its folder of settings.
    #[must_use]
    pub fn settings_folder(&self) -> String {
        format!("{SETTINGS}/{}", self.name)
    }

    /// Its file of settings.
    #[must_use]
    pub fn settings_file(&self) -> String {
        format!("{SETTINGS}/{}/{}", self.name, self.settings.0)
    }

    /// Its folder of data.
    #[must_use]
    pub fn data(&self) -> String {
        format!("{DATA}/{}", self.name)
    }

    /// Whether it asks the node on this computer.
    #[must_use]
    pub fn asks_node(&self) -> bool {
        self.name != "node" && self.settings.1.contains("127.0.0.1:9944")
    }

    /// The system unit. A service sees the system read-only, no home folder,
    /// no devices, no other processes; it writes to its own data folder and
    /// has no way to more rights.
    #[must_use]
    pub fn unit_text(&self) -> String {
        let unit = self.unit();
        let node = if self.asks_node() {
            " capita-node.service"
        } else {
            ""
        };
        let flags = if self.name == "node" {
            format!("EnvironmentFile={}\n", self.settings_file())
        } else {
            String::new()
        };
        // The node compiles the chain's program and must run what it made.
        let compiles = if self.compiles {
            ""
        } else {
            "MemoryDenyWriteExecute=yes\n"
        };
        let data = self.data();
        let settings = self.settings_folder();
        format!(
            "# Written by capita-host; an update writes it again. Own changes: systemctl edit {unit}\n\
             [Unit]\n\
             Description=Capita Money: {about}\n\
             After=network-online.target{node}\n\
             Wants=network-online.target{node}\n\
             ConditionPathExists={file}\n\
             \n\
             [Service]\n\
             User={unit}\n\
             Group={unit}\n\
             {flags}\
             ExecStart={PROGRAMS}/now/bin/{binary} {arguments}\n\
             WorkingDirectory={data}\n\
             Restart=always\n\
             RestartSec=10\n\
             TimeoutStopSec=60\n\
             UMask=0077\n\
             MemoryHigh={memory}\n\
             TasksMax=512\n\
             LimitNOFILE=65536\n\
             NoNewPrivileges=yes\n\
             CapabilityBoundingSet=\n\
             ProtectSystem=strict\n\
             TemporaryFileSystem={SETTINGS}:ro {DATA}:ro\n\
             BindReadOnlyPaths={settings}\n\
             BindPaths={data}\n\
             ProtectHome=yes\n\
             PrivateTmp=yes\n\
             PrivateDevices=yes\n\
             ProtectClock=yes\n\
             ProtectHostname=yes\n\
             ProtectControlGroups=yes\n\
             ProtectKernelLogs=yes\n\
             ProtectKernelModules=yes\n\
             ProtectKernelTunables=yes\n\
             ProtectProc=invisible\n\
             RestrictAddressFamilies=AF_INET AF_INET6 AF_NETLINK AF_UNIX\n\
             RestrictNamespaces=yes\n\
             RestrictRealtime=yes\n\
             RestrictSUIDSGID=yes\n\
             RemoveIPC=yes\n\
             LockPersonality=yes\n\
             {compiles}\
             SystemCallArchitectures=native\n\
             SystemCallFilter=@system-service\n\
             SystemCallFilter=~@privileged @resources\n\
             SystemCallErrorNumber=EPERM\n\
             \n\
             [Install]\n\
             WantedBy=multi-user.target\n",
            about = self.about,
            file = self.settings_file(),
            binary = self.binary,
            arguments = self.arguments,
            memory = self.memory,
        )
    }
}
