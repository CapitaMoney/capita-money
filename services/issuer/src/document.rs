// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The document check (ADR 0021): the chip of a passport or identity card,
//! read by the phone, and the person in front of its camera.
//!
//! 1. `POST /v1/document/start` – a session with the nonces of the phone
//!    check (ADR 0024) and of the chip.
//! 2. `POST /v1/document/moves` – a random challenge: head movements and
//!    one blink ([`crate::ondevice`]); again after a failed try, up to
//!    `ondevice.tries`.
//! 3. The phone reads the chip (EF.SOD, DG1, DG2, DG14, DG15) and films the
//!    challenge.
//! 4. `POST /v1/document/finish` – by the rules value `ondevice.policy`
//!    (ADR 0038):
//!    - `phone`: the phone ran the face check itself and sends DG2 only as
//!      its hashes and the [`Outcome`]; its attested key signed request
//!      digest v2 over all of it. Checked here: the phone, the chip (DG2 by
//!      its hash, [`capita_mrtd::check_chip_without_photo`]), the expiry,
//!      the outcome against the rules ([`capita_face::judge`]), a spot
//!      check drawn. No photo and no model here; a face print only when
//!      face dedup is on (ADR 0030): the print of the chip photo the phone
//!      computed, covered by the same signature.
//!    - `server` (ADR 0017, the fallback): DG2 and the frames come here;
//!      the same `capita-face` check runs here.
//!
//!    Name and date of birth from the chip make the person key; the claim
//!    is signed as by every other check.
//!
//! Nothing is kept: chip data, photo and frames live for one call. The face
//! print of the chip photo – measured here on the server path, by the phone
//! on the phone path – goes on to face dedup, which keeps it only when the
//! rules switch it on (rule 33, `crate::dedup`, ADR 0030).

use std::path::PathBuf;

use capita_attest::AttestError;
use capita_face::embed::Print;
use capita_face::live::{Fault, Step};
use capita_face::outcome::{request_digest as digest_v2, Outcome, Request as DigestV2};
use capita_face::{FaceCheck, Refusal as FaceRefusal};
use capita_mrtd::digests::GroupDigests;
use capita_mrtd::groups::ImageFormat;
use capita_mrtd::mrz::Mrz;
use capita_mrtd::pa::TrustList;
use capita_mrtd::{
    check_chip, check_chip_without_photo, Chip, ChipFiles, ChipProof, FilesWithoutPhoto, MrtdError,
};
use capita_person_key::canonical::{Date, Name};
use serde::Deserialize;

use crate::issue::Person;
use crate::ondevice::{FaceRules, Models, NoAdapter, Policy, Spot, SpotCheck};
use crate::phone::{request_digest, DigestParts, PhoneCheck, PhoneConfig, PhoneProof};

/// `[checks.document]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentConfig {
    /// Country signing certificates: a folder of PEM/DER files or an ICAO
    /// master list (`.ml`).
    pub trust: PathBuf,
    /// The face models (`services/face/fetch-models.sh`): served to the
    /// phones, and run here on the server path. Thresholds and challenge
    /// are rule values (`ondevice.*`).
    pub face_models: PathBuf,
    /// The phone check (ADR 0024). Required: a document check counts only
    /// from a checked phone.
    #[serde(default)]
    pub phone: Option<PhoneConfig>,
    /// Face dedup (rule 33, ADR 0030): its store and secret. Needed when the
    /// rules switch it on (`identity.face_dedup`); unused while they don't.
    #[serde(default)]
    pub dedup: Option<crate::dedup::DedupConfig>,
}

/// Why a document check fails.
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentRefusal {
    /// The phone that read the chip and filmed the face did not pass the
    /// phone check (ADR 0024).
    Phone(AttestError),
    /// The chip data are not genuine, or not readable.
    Chip(MrtdError),
    /// The document has expired.
    Expired,
    /// A date of the chip is not a day of the calendar.
    BadDate,
    /// The chip photo or a frame is not a readable picture.
    Picture(String),
    /// The face check said no – this try; another may pass (rule 35).
    Face(String),
    /// The request does not fit the service's policy (`ondevice.policy`).
    Request(String),
    /// A spot check holds the verification (ADR 0038).
    Spot(String),
    /// The service failed.
    System(String),
}

impl DocumentRefusal {
    /// Short code for the app.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Phone(_) => "phone",
            Self::Chip(_) => "chip",
            Self::Expired => "expired",
            Self::BadDate => "chip",
            Self::Picture(_) => "picture",
            Self::Face(_) => "face",
            Self::Request(_) => "request",
            Self::Spot(_) => "spot-check",
            Self::System(_) => "system",
        }
    }

    /// What went wrong, in words.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Phone(e) => e.to_string(),
            Self::Chip(e) => e.to_string(),
            Self::Expired => "the document has expired".into(),
            Self::BadDate => "a date on the chip is not a day of the calendar".into(),
            Self::Picture(e)
            | Self::Face(e)
            | Self::Request(e)
            | Self::Spot(e)
            | Self::System(e) => e.clone(),
        }
    }
}

/// What a document check established: the person the chip names, and the
/// face print of the chip photo for face dedup (rule 33), which keeps it
/// only when the rules switch it on.
pub struct Checked {
    /// Name and date of birth from the chip.
    pub person: Person,
    /// The face print of the chip photo; on the phone path only with face
    /// dedup on.
    pub print: Option<Print>,
}

/// What the phone signs as the outcome of a check without a face check: a
/// child's passport on a parent's phone.
pub const NO_FACE_CHECK: Outcome = Outcome {
    frames: 0,
    fault: 0,
    likeness: None,
    depth: None,
    blink_seen: false,
};

/// The chip check and the face check, loaded once.
pub struct DocumentCheck {
    trust: TrustList,
    rules: FaceRules,
    models: Models,
    face: Option<FaceCheck>,
    phone: PhoneCheck,
    spot: Box<dyn SpotCheck>,
}

/// What the phone read from the chip, but the photo.
pub struct ChipData {
    /// EF.SOD.
    pub sod: Vec<u8>,
    /// DG1.
    pub dg1: Vec<u8>,
    /// DG14, if the chip has it.
    pub dg14: Option<Vec<u8>>,
    /// DG15, if the chip has it.
    pub dg15: Option<Vec<u8>>,
    /// The chip's answer to the chip nonce (active authentication).
    pub active: Option<Vec<u8>>,
    /// Whether the phone ran chip authentication successfully.
    pub chip_authenticated: bool,
}

/// The face part of a finished document check.
pub enum FaceAnswer<'a> {
    /// The phone checked (`ondevice.policy` = `phone`): DG2's hashes and
    /// the outcome.
    Phone {
        /// DG2 under every hash algorithm.
        dg2: &'a GroupDigests,
        /// What the check on the phone found.
        outcome: &'a Outcome,
        /// The face print of the chip photo: sent exactly when face dedup
        /// is on.
        print: Option<&'a Print>,
    },
    /// The service checks (`server`): DG2 and the frames.
    Frames {
        /// DG2.
        dg2: &'a [u8],
        /// JPEG or PNG pictures.
        frames: &'a [Vec<u8>],
    },
}

/// What one document check session holds: its id, the 32-byte nonce of the
/// phone check and the 8-byte nonce for the chip.
pub struct Nonces<'a> {
    /// The session id.
    pub session: &'a str,
    /// The phone check's nonce.
    pub phone: &'a [u8; 32],
    /// The chip's nonce (active authentication).
    pub chip: &'a [u8; 8],
}

impl DocumentCheck {
    /// Loads trust list and face models (run here only on the server
    /// path), with the rule values of the face check.
    ///
    /// # Errors
    /// What could not be loaded.
    pub fn load(config: &DocumentConfig, rules: FaceRules) -> Result<Self, String> {
        let trust = TrustList::load(&config.trust).map_err(|e| e.to_string())?;
        if trust.is_empty() {
            return Err(format!(
                "{}: no country signing certificate",
                config.trust.display()
            ));
        }
        let phone = PhoneCheck::load(config.phone.as_ref().ok_or(
            "document check without [checks.document.phone]: a verification counts only from a checked phone (ADR 0024)",
        )?)?;
        let models = Models::load(&config.face_models)?;
        let face = match rules.policy {
            Policy::Phone => None,
            Policy::Server => Some(
                FaceCheck::load(&config.face_models, rules.settings.clone())
                    .map_err(|e| format!("{e:?}"))?,
            ),
        };
        Ok(Self {
            trust,
            rules,
            models,
            face,
            phone,
            spot: Box::new(NoAdapter::default()),
        })
    }

    /// From loaded parts ([`DocumentCheck::load`] reads them from a
    /// configuration). The server path needs `face`.
    ///
    /// # Errors
    /// Policy `server` without the face check.
    pub fn assemble(
        trust: TrustList,
        phone: PhoneCheck,
        rules: FaceRules,
        models: Models,
        face: Option<FaceCheck>,
    ) -> Result<Self, String> {
        if rules.policy == Policy::Server && face.is_none() {
            return Err("ondevice.policy = server needs the face models loaded".into());
        }
        Ok(Self {
            trust,
            rules,
            models,
            face,
            phone,
            spot: Box::new(NoAdapter::default()),
        })
    }

    /// The same with another spot-check adapter.
    #[must_use]
    pub fn with_spot_check(mut self, spot: Box<dyn SpotCheck>) -> Self {
        self.spot = spot;
        self
    }

    /// How many country signing certificates the trust list holds.
    #[must_use]
    pub fn countries(&self) -> usize {
        self.trust.len()
    }

    /// The kinds of phones the service can check.
    #[must_use]
    pub fn phones(&self) -> Vec<&'static str> {
        self.phone.kinds()
    }

    /// The rule values of the face check.
    #[must_use]
    pub const fn rules(&self) -> &FaceRules {
        &self.rules
    }

    /// The pinned face models.
    #[must_use]
    pub const fn models(&self) -> &Models {
        &self.models
    }

    /// The spot-check adapter's name.
    #[must_use]
    pub fn spot_check(&self) -> &'static str {
        self.spot.name()
    }

    /// A new challenge.
    ///
    /// # Errors
    /// If no random numbers are available.
    pub fn challenge(&self) -> Result<Vec<Step>, String> {
        self.rules.challenge()
    }

    /// Checks phone, chip and face, in this order, for the challenge
    /// `steps`. Answers the person the chip names.
    ///
    /// # Errors
    /// Why the check fails ([`DocumentRefusal`]); [`DocumentRefusal::Face`]
    /// may be tried again.
    pub fn finish(
        &self,
        nonces: &Nonces<'_>,
        steps: &[Step],
        chip: &ChipData,
        answer: &FaceAnswer<'_>,
        phone: &PhoneProof,
        now: u64,
    ) -> Result<Checked, DocumentRefusal> {
        match (self.rules.policy, answer) {
            (Policy::Phone, FaceAnswer::Phone { dg2, outcome, print }) => {
                match (self.rules.dedup, print) {
                    (true, None) => Err(DocumentRefusal::Request(
                        "this service looks for second accounts (identity.face_dedup): send the face print of the chip photo (print), never the photo".into(),
                    )),
                    (false, Some(_)) => Err(DocumentRefusal::Request(
                        "this service keeps no face print (identity.face_dedup off): send none".into(),
                    )),
                    _ => self.finish_phone(nonces, steps, chip, dg2, outcome, *print, phone, now),
                }
            }
            (Policy::Server, FaceAnswer::Frames { dg2, frames }) => {
                self.finish_server(nonces, steps, chip, dg2, frames, phone, now)
            }
            (Policy::Phone, FaceAnswer::Frames { .. }) => Err(DocumentRefusal::Request(
                "this service checks faces on the phone (ondevice.policy = phone): send dg2Digests and outcome, never the photo".into(),
            )),
            (Policy::Server, FaceAnswer::Phone { .. }) => Err(DocumentRefusal::Request(
                "this service checks faces itself (ondevice.policy = server): send dg2 and frames".into(),
            )),
        }
    }

    /// Checks phone and chip of a child's passport, read on the phone of a
    /// parent (ADR 0052): no face check, no print, no spot check, wherever
    /// the face check runs. The phone signs the same digest as after a face
    /// check, with no steps and [`NO_FACE_CHECK`] as the outcome. Only for a
    /// session opened for a child: its claim states `children.level`.
    ///
    /// # Errors
    /// Why the check fails ([`DocumentRefusal`]).
    pub fn finish_child(
        &self,
        nonces: &Nonces<'_>,
        chip: &ChipData,
        dg2: &GroupDigests,
        phone: &PhoneProof,
        now: u64,
    ) -> Result<Person, DocumentRefusal> {
        self.check_phone_and_chip(nonces, &[], chip, dg2, &NO_FACE_CHECK, None, phone, now)
    }

    /// Checks phone and face of somebody without a document (ADR 0195). In
    /// place of the chip photo stands the first straight picture of this very
    /// check, so the face is compared with itself: what counts is that a
    /// living person moved as asked. The phone signs the same digest as after
    /// a document check, with no chip data and `line` in place of DG1.
    ///
    /// # Errors
    /// Why the check fails ([`DocumentRefusal`]); [`DocumentRefusal::Face`]
    /// may be tried again.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_vouched(
        &self,
        nonces: &Nonces<'_>,
        steps: &[Step],
        line: &str,
        outcome: &Outcome,
        print: &Print,
        phone: &PhoneProof,
        now: u64,
    ) -> Result<(), DocumentRefusal> {
        let digest = digest_v2(&DigestV2 {
            nonce: nonces.phone,
            session: nonces.session,
            sod: &[],
            dg1: line.as_bytes(),
            dg14: None,
            dg15: None,
            active: None,
            chip_authenticated: false,
            dg2: &GroupDigests::of(&[]),
            steps,
            detector: &self.models.detector,
            recogniser: &self.models.recogniser,
            outcome,
            print: Some(print),
        });
        self.phone
            .check(phone, nonces.phone, &digest, now)
            .map_err(DocumentRefusal::Phone)?;
        capita_face::judge(outcome, &self.rules.settings, steps)
            .map_err(|refusal| DocumentRefusal::Face(face_words(&refusal)))?;
        let drawn = self.rules.draw().map_err(DocumentRefusal::System)?;
        match self.spot.after(drawn) {
            Spot::Go => Ok(()),
            Spot::Hold(words) => Err(DocumentRefusal::Spot(words)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_phone(
        &self,
        nonces: &Nonces<'_>,
        steps: &[Step],
        chip: &ChipData,
        dg2: &GroupDigests,
        outcome: &Outcome,
        print: Option<&Print>,
        phone: &PhoneProof,
        now: u64,
    ) -> Result<Checked, DocumentRefusal> {
        let person =
            self.check_phone_and_chip(nonces, steps, chip, dg2, outcome, print, phone, now)?;
        capita_face::judge(outcome, &self.rules.settings, steps)
            .map_err(|refusal| DocumentRefusal::Face(face_words(&refusal)))?;
        let drawn = self.rules.draw().map_err(DocumentRefusal::System)?;
        match self.spot.after(drawn) {
            Spot::Go => Ok(Checked {
                person,
                print: print.cloned(),
            }),
            Spot::Hold(words) => Err(DocumentRefusal::Spot(words)),
        }
    }

    /// The phone check and the chip check without the photo: who the
    /// document names.
    #[allow(clippy::too_many_arguments)]
    fn check_phone_and_chip(
        &self,
        nonces: &Nonces<'_>,
        steps: &[Step],
        chip: &ChipData,
        dg2: &GroupDigests,
        outcome: &Outcome,
        print: Option<&Print>,
        phone: &PhoneProof,
        now: u64,
    ) -> Result<Person, DocumentRefusal> {
        let digest = digest_v2(&DigestV2 {
            nonce: nonces.phone,
            session: nonces.session,
            sod: &chip.sod,
            dg1: &chip.dg1,
            dg14: chip.dg14.as_deref(),
            dg15: chip.dg15.as_deref(),
            active: chip.active.as_deref(),
            chip_authenticated: chip.chip_authenticated,
            dg2,
            steps,
            detector: &self.models.detector,
            recogniser: &self.models.recogniser,
            outcome,
            print,
        });
        self.phone
            .check(phone, nonces.phone, &digest, now)
            .map_err(DocumentRefusal::Phone)?;
        let facts = check_chip_without_photo(
            &FilesWithoutPhoto {
                sod: &chip.sod,
                dg1: &chip.dg1,
                dg2,
                dg14: chip.dg14.as_deref(),
                dg15: chip.dg15.as_deref(),
            },
            &ChipProof {
                nonce: nonces.chip,
                active: chip.active.as_deref(),
                chip_authenticated: chip.chip_authenticated,
            },
            &self.trust,
        )
        .map_err(DocumentRefusal::Chip)?;
        person_of_mrz(&facts.mrz, now)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_server(
        &self,
        nonces: &Nonces<'_>,
        steps: &[Step],
        chip: &ChipData,
        dg2: &[u8],
        frames: &[Vec<u8>],
        phone: &PhoneProof,
        now: u64,
    ) -> Result<Checked, DocumentRefusal> {
        let face = self
            .face
            .as_ref()
            .ok_or_else(|| DocumentRefusal::System("face models not loaded".into()))?;
        let digest = request_digest(
            nonces.phone,
            nonces.session,
            &DigestParts {
                sod: &chip.sod,
                dg1: &chip.dg1,
                dg2,
                dg14: chip.dg14.as_deref(),
                dg15: chip.dg15.as_deref(),
                active: chip.active.as_deref(),
                chip_authenticated: chip.chip_authenticated,
                frames,
            },
        );
        self.phone
            .check(phone, nonces.phone, &digest, now)
            .map_err(DocumentRefusal::Phone)?;
        let read = check_chip(
            &ChipFiles {
                sod: &chip.sod,
                dg1: &chip.dg1,
                dg2,
                dg14: chip.dg14.as_deref(),
                dg15: chip.dg15.as_deref(),
            },
            &ChipProof {
                nonce: nonces.chip,
                active: chip.active.as_deref(),
                chip_authenticated: chip.chip_authenticated,
            },
            &self.trust,
        )
        .map_err(DocumentRefusal::Chip)?;
        let person = person_of(&read, now)?;
        let photo = photo_of(&read)?;
        let mut pictures = Vec::with_capacity(frames.len());
        for frame in frames {
            pictures.push(
                capita_face::picture_from_bytes(frame)
                    .map_err(|e| DocumentRefusal::Picture(format!("{e:?}")))?,
            );
        }
        match face.check_steps(steps, &photo, &pictures) {
            Ok(Ok(passed)) => Ok(Checked {
                person,
                print: Some(passed.document),
            }),
            Ok(Err(refusal)) => Err(DocumentRefusal::Face(face_words(&refusal))),
            Err(e) => Err(DocumentRefusal::System(format!("{e:?}"))),
        }
    }
}

/// What the person reads after a failed try: what to do better, never a
/// final no (rule 35).
#[must_use]
pub fn face_words(refusal: &FaceRefusal) -> String {
    match refusal {
        FaceRefusal::Challenge => "the steps were asked for too long ago; try again".into(),
        FaceRefusal::FrameCount => "too few or too many pictures; try again".into(),
        FaceRefusal::DocumentPhoto => "the photo on the chip shows no single face".into(),
        FaceRefusal::NotLive(Fault::NoBlink) => {
            "the closed eyes were not seen; close them a moment when asked, then try again".into()
        }
        FaceRefusal::NotLive(Fault::NoFace(_) | Fault::TooSmall(_)) => {
            "the face was not seen well enough; hold the phone closer, in good light, and try again"
                .into()
        }
        FaceRefusal::NotLive(Fault::SeveralFaces(_)) => {
            "more than one face was seen; be alone in the picture and try again".into()
        }
        FaceRefusal::NotLive(_) => {
            "the movements were not seen in one take; follow the steps slowly and try again".into()
        }
        FaceRefusal::Flat { .. } => {
            "the face did not look three-dimensional; turn the head a little further and try again"
                .into()
        }
        FaceRefusal::NotSamePerson { .. } => {
            "the face could not be matched with the document; try again in good light, or verify with Didit"
                .into()
        }
    }
}

/// Name and date of birth from a checked chip; refuses an expired document.
///
/// # Errors
/// [`DocumentRefusal::Expired`], [`DocumentRefusal::BadDate`].
pub fn person_of(chip: &Chip, now: u64) -> Result<Person, DocumentRefusal> {
    person_of_mrz(&chip.mrz, now)
}

/// [`person_of`] from the machine-readable zone alone.
///
/// # Errors
/// [`DocumentRefusal::Expired`], [`DocumentRefusal::BadDate`].
pub fn person_of_mrz(mrz: &Mrz, now: u64) -> Result<Person, DocumentRefusal> {
    let today = Date::from_days_since_epoch(now / 86_400)
        .ok_or_else(|| DocumentRefusal::System("clock outside the calendar".into()))?;
    let expiry = Date::new(mrz.expiry.expiry_year(), mrz.expiry.mm, mrz.expiry.dd)
        .map_err(|_| DocumentRefusal::BadDate)?;
    if expiry < today {
        return Err(DocumentRefusal::Expired);
    }
    let born = Date::new(
        mrz.birth.birth_year(today.year()),
        mrz.birth.mm,
        mrz.birth.dd,
    )
    .map_err(|_| DocumentRefusal::BadDate)?;
    Ok(Person::NameBirthdate {
        name: Name {
            family: mrz.family_name.clone(),
            given: mrz.given_names.clone(),
        },
        born,
        place_of_birth: None,
    })
}

fn photo_of(chip: &Chip) -> Result<image::RgbImage, DocumentRefusal> {
    match chip.photo_format {
        ImageFormat::Jpeg => capita_face::picture_from_bytes(&chip.photo)
            .map_err(|e| DocumentRefusal::Picture(format!("{e:?}"))),
        ImageFormat::Jpeg2000 => {
            let image = jpeg2k::Image::from_bytes(&chip.photo)
                .map_err(|e| DocumentRefusal::Picture(format!("JPEG 2000: {e}")))?;
            let dynamic: image::DynamicImage = (&image)
                .try_into()
                .map_err(|e| DocumentRefusal::Picture(format!("JPEG 2000: {e}")))?;
            Ok(dynamic.to_rgb8())
        }
    }
}
