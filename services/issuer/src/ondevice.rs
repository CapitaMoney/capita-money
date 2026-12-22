// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The face check of a document verification as the rules place it
//! (ADR 0038, rules values `ondevice.*`).
//!
//! - **Where it runs** ([`Policy`]): in the attested app (`phone`, the
//!   default) – the phone sends DG2 only as its hashes and the outcome of
//!   the check, signed with its attested key over request digest v2
//!   ([`capita_face::outcome::request_digest`]); this service only judges
//!   the numbers ([`capita_face::judge`]) and needs no face model – or here
//!   (`server`, ADR 0017, the fallback): the phone sends DG2 and the frames.
//! - **The challenge** comes from here in both cases: random head
//!   movements and one blink, up to `ondevice.tries` per session; a failed
//!   try is never final (rule 35).
//! - **Spot checks** ([`SpotCheck`]): one in `ondevice.spot_check_one_in`
//!   on-device verifications, drawn after the phone's result arrived. A
//!   hook: [`NoAdapter`] only counts until the Didit adapter (task 2.10)
//!   exists.
//! - **The models** ([`Models`]): the two files pinned by SHA-256, served
//!   to the app (`GET /v1/face-models/<file>`) – the app checks the hash as
//!   well, and the hashes are part of what the phone signs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use capita_face::live::Step;
use capita_face::Settings;
use capita_rulefile::{FacePolicy, PassiveCheck, RuleSet};
use sha2::{Digest, Sha256};

/// Where the face check runs (`ondevice.policy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// In the attested app.
    Phone,
    /// Here (ADR 0017).
    Server,
}

impl Policy {
    /// The word of the rules file.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Server => "server",
        }
    }
}

/// How long a challenge may be answered, in seconds: filming and, on the
/// phone, the check itself (WebAssembly, no GPU). A technical value.
pub const CHALLENGE_SECS: u64 = 180;

/// The rule values of the face check.
#[derive(Clone, Debug)]
pub struct FaceRules {
    /// Where it runs.
    pub policy: Policy,
    /// Thresholds and challenge, as `capita-face` takes them.
    pub settings: Settings,
    /// Challenges per session.
    pub tries: u8,
    /// One in this many on-device verifications gets a spot check; 0 =
    /// none.
    pub spot_check_one_in: u32,
    /// Face dedup is on (`identity.face_dedup`, ADR 0030): on the phone
    /// path the phone sends the face print of the chip photo – never the
    /// photo – signed with the rest; off, it sends none.
    pub dedup: bool,
}

impl FaceRules {
    /// Whether `steps` are a challenge of these rules.
    #[must_use]
    pub fn asks(&self, steps: &[Step]) -> bool {
        let blinks = steps.iter().filter(|s| matches!(s, Step::Blink)).count();
        blinks == usize::from(self.settings.blink)
            && steps.len().saturating_sub(blinks) == self.settings.moves.min(8)
    }

    /// The values of a (checked) rules file.
    // Shares become the floating-point thresholds of `capita-face`: image
    // measures, not money.
    #[allow(clippy::float_arithmetic, clippy::cast_precision_loss)]
    #[must_use]
    pub fn from_set(set: &RuleSet) -> Self {
        let o = &set.ondevice;
        let share = |p: &capita_rulefile::units::Percent| p.0.ppm() as f32 / 1_000_000.0;
        let settings = Settings {
            same_person: share(&o.same_person.value),
            moves: usize::from(o.moves.value),
            blink: o.blink.value,
            blink_share: share(&o.blink_share.value),
            depth_min: match o.passive.value {
                PassiveCheck::Depth => Some(share(&o.depth_min.value)),
                PassiveCheck::Off => None,
            },
            valid_for: std::time::Duration::from_secs(CHALLENGE_SECS),
            ..Settings::default()
        };
        Self {
            policy: match o.policy.value {
                FacePolicy::Phone => Policy::Phone,
                FacePolicy::Server => Policy::Server,
            },
            settings,
            tries: o.tries.value,
            spot_check_one_in: o.spot_check_one_in.value,
            dedup: set.identity.face_dedup.value,
        }
    }

    /// A new challenge.
    ///
    /// # Errors
    /// If no random numbers are available.
    pub fn challenge(&self) -> Result<Vec<Step>, String> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "no random numbers".to_owned())?;
        Ok(capita_face::steps_from(
            &random,
            self.settings.moves.min(8),
            self.settings.blink,
        ))
    }

    /// Whether this verification is drawn for a spot check.
    ///
    /// # Errors
    /// If no random numbers are available.
    pub fn draw(&self) -> Result<bool, String> {
        if self.spot_check_one_in == 0 {
            return Ok(false);
        }
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|_| "no random numbers".to_owned())?;
        Ok(u64::from_le_bytes(random).checked_rem(u64::from(self.spot_check_one_in)) == Some(0))
    }
}

/// What a spot check lets happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Issue the claim now.
    Go,
    /// Hold it until the spot check is done; the words for the person.
    Hold(String),
}

/// The hook for Didit spot checks of on-device verifications (ADR 0038).
pub trait SpotCheck: Send + Sync {
    /// Called once per on-device verification that passed; `drawn` says
    /// whether it was drawn for a spot check.
    fn after(&self, drawn: bool) -> Spot;
    /// Name, for the log and `/v1/info`.
    fn name(&self) -> &'static str;
}

/// No Didit adapter yet (task 2.10): counts, keeps no personal data, lets
/// every verification go on.
#[derive(Debug, Default)]
pub struct NoAdapter {
    passed: AtomicU64,
    drawn: AtomicU64,
}

impl NoAdapter {
    /// On-device verifications passed, and drawn for a spot check, since
    /// the start.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (
            self.passed.load(Ordering::Relaxed),
            self.drawn.load(Ordering::Relaxed),
        )
    }
}

impl SpotCheck for NoAdapter {
    fn after(&self, drawn: bool) -> Spot {
        self.passed.fetch_add(1, Ordering::Relaxed);
        if drawn {
            self.drawn.fetch_add(1, Ordering::Relaxed);
        }
        Spot::Go
    }

    fn name(&self) -> &'static str {
        "none (counted only; Didit adapter: task 2.10)"
    }
}

/// The two face models, pinned by SHA-256.
#[derive(Clone, Debug)]
pub struct Models {
    folder: PathBuf,
    /// SHA-256 of the detector.
    pub detector: [u8; 32],
    /// SHA-256 of the recogniser.
    pub recogniser: [u8; 32],
    sizes: [u64; 2],
}

fn pin(hex: &str) -> Result<[u8; 32], String> {
    crate::unhex_n::<32>(hex).ok_or_else(|| "a pinned model hash is not 32 bytes".to_owned())
}

impl Models {
    /// Checks both files in `folder` against their pins.
    ///
    /// # Errors
    /// A file missing or not the pinned one.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let mut sizes = [0u64; 2];
        for (slot, (file, want)) in sizes.iter_mut().zip([
            (capita_face::DETECTOR_FILE, capita_face::DETECTOR_SHA256),
            (capita_face::RECOGNISER_FILE, capita_face::RECOGNISER_SHA256),
        ]) {
            let path = folder.join(file);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if crate::hex(&Sha256::digest(&bytes)) != want {
                return Err(format!(
                    "{}: not the pinned model (services/face/fetch-models.sh)",
                    path.display()
                ));
            }
            *slot = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        }
        Ok(Self {
            folder: folder.to_owned(),
            detector: pin(capita_face::DETECTOR_SHA256)?,
            recogniser: pin(capita_face::RECOGNISER_SHA256)?,
            sizes,
        })
    }

    /// The pins, with the files in `folder` not read (tests; their sizes
    /// show as 0).
    ///
    /// # Errors
    /// Never, but for a broken pin.
    pub fn pinned(folder: &Path) -> Result<Self, String> {
        Ok(Self {
            folder: folder.to_owned(),
            detector: pin(capita_face::DETECTOR_SHA256)?,
            recogniser: pin(capita_face::RECOGNISER_SHA256)?,
            sizes: [0, 0],
        })
    }

    /// The path of a model file by its name; `None` for any other name.
    #[must_use]
    pub fn path(&self, name: &str) -> Option<PathBuf> {
        [capita_face::DETECTOR_FILE, capita_face::RECOGNISER_FILE]
            .contains(&name)
            .then(|| self.folder.join(name))
    }

    /// Name, SHA-256 and size of each file, for `/v1/info`.
    #[must_use]
    pub fn list(&self) -> Vec<(&'static str, &'static str, u64)> {
        vec![
            (
                capita_face::DETECTOR_FILE,
                capita_face::DETECTOR_SHA256,
                self.sizes[0],
            ),
            (
                capita_face::RECOGNISER_FILE,
                capita_face::RECOGNISER_SHA256,
                self.sizes[1],
            ),
        ]
    }
}
