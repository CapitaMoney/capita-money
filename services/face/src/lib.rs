// Capita Money – capita-face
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

//! Face check of a document verification: is the person in front of the
//! camera alive, and the person on the identity document?
//!
//! 1. The identity service issues a [`Challenge`]: a random order of head
//!    movements and, by the rules, one "close your eyes" step; valid for a
//!    short time, usable once.
//! 2. The app films the person: straight, the steps, straight again.
//! 3. [`FaceCheck::measure`] takes the document photo (from the chip) and
//!    the frames; it finds one face per frame ([`detect`]), checks the
//!    steps and that it is one take ([`live`], [`eyes`]), measures the depth
//!    of the face ([`depth`]) and compares both straight looks with the
//!    document photo ([`align`], [`embed`]). It reports numbers: an
//!    [`outcome::Outcome`].
//! 4. [`judge`] applies the thresholds of the rules file to the numbers.
//!
//! Where it runs (ADR 0038, rules value `ondevice.policy`): in the attested
//! app (`capita-face-wasm`), which signs the outcome with the phone's key
//! ([`outcome::request_digest`]) – the photo never leaves the phone, the
//! identity service only judges; or, as the fallback, in the identity
//! service ([`FaceCheck::check`], ADR 0017). Same code either way. Nothing
//! is kept: pictures and face prints live in memory for the length of one
//! call. The print of the document photo is handed back in [`Passed`]: face
//! dedup in the identity service keeps it when the rules switch it on (rule
//! 33, ADR 0030; server check only).

pub mod align;
pub mod depth;
pub mod detect;
pub mod embed;
pub mod eyes;
pub mod live;
pub mod measure;
pub mod outcome;

use detect::{Detector, Face};
use embed::Recogniser;
pub use image::RgbImage;
use live::{Fault, Limits, Pose, Step};
use outcome::Outcome;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A point in a picture, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Right.
    pub x: f32,
    /// Down.
    pub y: f32,
}

/// Something went wrong before any decision was possible.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// A model file is missing or unusable.
    Model(String),
    /// A picture is unreadable.
    Picture(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Model(m) => write!(f, "model: {m}"),
            Error::Picture(m) => write!(f, "picture: {m}"),
        }
    }
}
impl std::error::Error for Error {}

/// File names of the two models in the models folder (`fetch-models.sh`).
pub const DETECTOR_FILE: &str = "face_detection_yunet_2023mar.onnx";
/// See [`DETECTOR_FILE`].
pub const RECOGNISER_FILE: &str = "face_recognition_sface_2021dec.onnx";
/// SHA-256 of [`DETECTOR_FILE`], as `fetch-models.sh` pins it.
pub const DETECTOR_SHA256: &str =
    "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4";
/// SHA-256 of [`RECOGNISER_FILE`].
pub const RECOGNISER_SHA256: &str =
    "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79";

/// Values of the check. The thresholds and the challenge are rule values
/// (`ondevice.*`, ADR 0038); frames, validity and limits technical values
/// (ADR 0017).
#[derive(Clone, Debug)]
pub struct Settings {
    /// Same person from this likeness (cosine) on. 0.363 = value published
    /// with SFace for its test sets (`ondevice.same_person`).
    pub same_person: f32,
    /// Movements per challenge (`ondevice.moves`).
    pub moves: usize,
    /// One "close your eyes" step per challenge (`ondevice.blink`).
    pub blink: bool,
    /// Eyes count as closed below this share of the person's open-eye
    /// height (`ondevice.blink_share`).
    pub blink_share: f32,
    /// Least nose parallax, in eye distances; `None` = no passive check
    /// (`ondevice.passive`, `ondevice.depth_min`).
    pub depth_min: Option<f32>,
    /// How long a challenge may be answered.
    pub valid_for: Duration,
    /// Fewest and most frames per answer.
    pub frames: (usize, usize),
    /// Limits of the movement check.
    pub limits: Limits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            same_person: 0.363,
            moves: 2,
            blink: true,
            blink_share: 0.6,
            depth_min: Some(0.04),
            valid_for: Duration::from_secs(60),
            frames: (4, 60),
            limits: Limits::default(),
        }
    }
}

/// What the person is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Challenge {
    /// Random, 32 hex digits; names the challenge in the answer.
    pub id: String,
    /// In this order, between a straight look at the start and at the end.
    pub steps: Vec<Step>,
}

/// The answer to a challenge was not accepted. Never final (rule 35): the
/// person may try again, then Didit.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// Unknown, used or expired challenge.
    Challenge,
    /// Too few or too many frames.
    FrameCount,
    /// The document photo shows no face, or more than one.
    DocumentPhoto,
    /// The frames do not show the steps of a living person in one take.
    NotLive(Fault),
    /// The face showed no depth while it moved: a picture?
    Flat {
        /// Depth found, in eye distances.
        depth: Option<f32>,
    },
    /// Alive, but not the person of the document.
    NotSamePerson {
        /// Likeness found (cosine).
        likeness: f32,
    },
}

/// The numbers passed the thresholds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    /// Likeness of the weaker of the two straight looks (cosine).
    pub likeness: f32,
    /// Depth of the face, in eye distances.
    pub depth: Option<f32>,
}

/// Accepted by the server check: alive and the person of the document.
#[derive(Clone, Debug, PartialEq)]
pub struct Passed {
    /// Likeness of the weaker of the two straight looks (cosine).
    pub likeness: f32,
    /// Depth of the face, in eye distances.
    pub depth: Option<f32>,
    /// The face print of the document photo. Face dedup keeps it when the
    /// rules switch it on (rule 33, ADR 0030); otherwise it is dropped with
    /// the call.
    pub document: embed::Print,
}

/// What [`FaceCheck::measure`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    /// The numbers.
    pub outcome: Outcome,
    /// The print of the document photo, if it showed one face.
    pub document: Option<embed::Print>,
}

/// Applies the thresholds of `settings` to an outcome of the challenge
/// `steps` – the identity service's half of the check, without a model.
///
/// # Errors
/// The [`Refusal`]: liveness first, then likeness.
pub fn judge(o: &Outcome, settings: &Settings, steps: &[Step]) -> Result<Judged, Refusal> {
    let (lo, hi) = settings.frames;
    let n = usize::from(o.frames);
    if n < lo || n > hi {
        return Err(Refusal::FrameCount);
    }
    if o.fault == outcome::DOCUMENT_PHOTO {
        return Err(Refusal::DocumentPhoto);
    }
    if o.fault != 0 {
        return Err(Refusal::NotLive(
            o.live_fault().unwrap_or(Fault::WrongMoves),
        ));
    }
    if steps.contains(&Step::Blink) && !o.blink_seen {
        return Err(Refusal::NotLive(Fault::NoBlink));
    }
    if let Some(min) = settings.depth_min {
        if !o.depth.is_some_and(|d| d >= min) {
            return Err(Refusal::Flat { depth: o.depth });
        }
    }
    let likeness = o.likeness.filter(|l| l.is_finite()).unwrap_or(-1.0);
    if likeness >= settings.same_person {
        Ok(Judged {
            likeness,
            depth: o.depth,
        })
    } else {
        Err(Refusal::NotSamePerson { likeness })
    }
}

/// Detector, recogniser and the open challenges.
pub struct FaceCheck {
    detector: Detector,
    recogniser: Recogniser,
    /// Values of the check.
    pub settings: Settings,
    open: Mutex<HashMap<String, (Vec<Step>, Instant)>>,
}

impl FaceCheck {
    /// Load both models from `folder`.
    pub fn load(folder: &Path, settings: Settings) -> Result<Self, Error> {
        Ok(Self::with(
            Detector::load(&folder.join(DETECTOR_FILE))?,
            Recogniser::load(&folder.join(RECOGNISER_FILE))?,
            settings,
        ))
    }

    /// Both models from their bytes (the app: downloaded and checked
    /// against [`DETECTOR_SHA256`], [`RECOGNISER_SHA256`] by the caller).
    pub fn from_bytes(
        detector: &[u8],
        recogniser: &[u8],
        settings: Settings,
    ) -> Result<Self, Error> {
        Ok(Self::with(
            Detector::from_bytes(detector)?,
            Recogniser::from_bytes(recogniser)?,
            settings,
        ))
    }

    fn with(detector: Detector, recogniser: Recogniser, settings: Settings) -> Self {
        Self {
            detector,
            recogniser,
            settings,
            open: Mutex::new(HashMap::new()),
        }
    }

    /// A new challenge: random movements, no movement twice in a row, and
    /// with [`Settings::blink`] one blink at a random place.
    pub fn challenge(&self) -> Result<Challenge, Error> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| Error::Model(format!("random: {e}")))?;
        let id: String = seed.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let steps = steps_from(&seed[16..], self.settings.moves.min(8), self.settings.blink);
        let now = Instant::now();
        if let Ok(mut open) = self.open.lock() {
            open.retain(|_, (_, t)| now.duration_since(*t) <= self.settings.valid_for);
            open.insert(id.clone(), (steps.clone(), now));
        }
        Ok(Challenge { id, steps })
    }

    /// All faces in a picture.
    pub fn faces(&self, img: &RgbImage) -> Result<Vec<Face>, Error> {
        self.detector.detect(img)
    }

    /// Likeness of the strongest face in each of two pictures; `None` if one shows no face.
    pub fn compare(&self, a: &RgbImage, b: &RgbImage) -> Result<Option<f32>, Error> {
        let (Some(pa), Some(pb)) = (self.print_of_strongest(a)?, self.print_of_strongest(b)?)
        else {
            return Ok(None);
        };
        Ok(Some(pa.cosine(&pb)))
    }

    /// The print of the strongest face in a picture; `None` if it shows no
    /// face.
    pub fn print_of(&self, img: &RgbImage) -> Result<Option<embed::Print>, Error> {
        self.print_of_strongest(img)
    }

    fn print_of_strongest(&self, img: &RgbImage) -> Result<Option<embed::Print>, Error> {
        let faces = self.detector.detect(img)?;
        let Some(f) = faces.first() else {
            return Ok(None);
        };
        self.print(img, f).map(Some)
    }

    fn print(&self, img: &RgbImage, f: &Face) -> Result<embed::Print, Error> {
        let crop = align::crop(img, &f.landmarks)
            .ok_or_else(|| Error::Picture("face cannot be cut out".into()))?;
        self.recogniser.print(&crop)
    }

    /// Check the answer to challenge `id` on the server (ADR 0017, the
    /// fallback). The challenge is used up either way.
    pub fn check(
        &self,
        id: &str,
        document: &RgbImage,
        frames: &[RgbImage],
    ) -> Result<Result<Passed, Refusal>, Error> {
        let taken = self.open.lock().ok().and_then(|mut open| open.remove(id));
        let Some((steps, issued)) = taken else {
            return Ok(Err(Refusal::Challenge));
        };
        if issued.elapsed() > self.settings.valid_for {
            return Ok(Err(Refusal::Challenge));
        }
        self.check_steps(&steps, document, frames)
    }

    /// The check of head movements only, without the challenge bookkeeping
    /// (tests, command line).
    pub fn check_moves(
        &self,
        moves: &[Pose],
        document: &RgbImage,
        frames: &[RgbImage],
    ) -> Result<Result<Passed, Refusal>, Error> {
        let steps: Vec<Step> = moves
            .iter()
            .filter(|p| **p != Pose::Straight)
            .map(|p| Step::Move(*p))
            .collect();
        self.check_steps(&steps, document, frames)
    }

    /// [`FaceCheck::measure`], then [`judge`].
    pub fn check_steps(
        &self,
        steps: &[Step],
        document: &RgbImage,
        frames: &[RgbImage],
    ) -> Result<Result<Passed, Refusal>, Error> {
        let m = self.measure(steps, document, frames)?;
        Ok(judge(&m.outcome, &self.settings, steps).and_then(|j| {
            m.document
                .map(|document| Passed {
                    likeness: j.likeness,
                    depth: j.depth,
                    document,
                })
                .ok_or(Refusal::DocumentPhoto)
        }))
    }

    /// Everything the check finds in the answer to `steps`, as numbers.
    /// Frames outside [`Settings::frames`] are not looked at.
    pub fn measure(
        &self,
        steps: &[Step],
        document: &RgbImage,
        frames: &[RgbImage],
    ) -> Result<Measured, Error> {
        let n = frames.len();
        let fault = |code: u8| Measured {
            outcome: Outcome::fault(n, code),
            document: None,
        };
        let (lo, hi) = self.settings.frames;
        if n < lo || n > hi {
            return Ok(fault(0));
        }
        let doc_faces = self.detector.detect(document)?;
        let [doc_face] = doc_faces.as_slice() else {
            return Ok(fault(outcome::DOCUMENT_PHOTO));
        };
        let (outcome, document) =
            self.measure_take(steps, |_| self.print(document, doc_face), frames)?;
        Ok(Measured { outcome, document })
    }

    /// The same for somebody without a document (ADR 0195): nothing to
    /// compare the take with but itself. The print is the one of its first
    /// straight look, the likeness how much the last one is the same person.
    pub fn measure_alone(&self, steps: &[Step], frames: &[RgbImage]) -> Result<Measured, Error> {
        let (outcome, document) =
            self.measure_take(steps, |first| Ok(first.clone()), frames)?;
        Ok(Measured { outcome, document })
    }

    /// The same against a face print kept from an earlier check, in place of
    /// a document photo: the look into the camera that opens a vote (ADR
    /// 0053).
    pub fn measure_against(
        &self,
        steps: &[Step],
        person: &embed::Print,
        frames: &[RgbImage],
    ) -> Result<Outcome, Error> {
        self.measure_take(steps, |_| Ok(person.clone()), frames)
            .map(|(outcome, _)| outcome)
    }

    /// The take, and the print of the person it was compared with – made
    /// only once the take shows somebody who followed the steps, out of the
    /// print of its first straight look if need be.
    fn measure_take(
        &self,
        steps: &[Step],
        person: impl FnOnce(&embed::Print) -> Result<embed::Print, Error>,
        frames: &[RgbImage],
    ) -> Result<(Outcome, Option<embed::Print>), Error> {
        let n = frames.len();
        let fault = |code: u8| (Outcome::fault(n, code), None);
        let (lo, hi) = self.settings.frames;
        if n < lo || n > hi {
            return Ok(fault(0));
        }
        let faces = frames
            .iter()
            .map(|f| self.detector.detect(f))
            .collect::<Result<Vec<_>, _>>()?;
        let eyes: Vec<Option<f32>> = if steps.contains(&Step::Blink) {
            faces
                .iter()
                .zip(frames)
                .map(|(fs, img)| match fs.as_slice() {
                    [f] => align::crop(img, &f.landmarks).and_then(|c| eyes::openness(&c)),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let s = &self.settings;
        let take = match live::check_steps(&faces, &eyes, steps, &s.limits, s.blink_share) {
            Ok(t) => t,
            Err(f) => return Ok(fault(f.code())),
        };
        let one: Vec<&Face> = faces.iter().filter_map(|v| v.first()).collect();
        let depth = depth::of_take(&one, take.first, &take.moves);
        let pick = |i: usize| -> Result<embed::Print, Error> {
            let (img, f) = frames
                .get(i)
                .zip(one.get(i))
                .ok_or_else(|| Error::Picture("frame".into()))?;
            self.print(img, f)
        };
        let first = pick(take.first)?;
        let person = person(&first)?;
        let likeness = live::likeness(&person, &first, &pick(take.last)?);
        let outcome = Outcome {
            frames: u16::try_from(n).unwrap_or(u16::MAX),
            fault: 0,
            likeness: Some(likeness),
            depth,
            blink_seen: take.blink.is_some(),
        };
        Ok((outcome, Some(person)))
    }
}

/// `moves` random movements from `random` – none twice in a row – and with
/// `blink` one blink at a random place among them.
pub fn steps_from(random: &[u8], moves: usize, blink: bool) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::with_capacity(moves + 1);
    for b in random.iter().take(moves) {
        let left: Vec<Pose> = live::MOVES
            .iter()
            .copied()
            .filter(|m| out.last() != Some(&Step::Move(*m)))
            .collect();
        if let Some(m) = left.get(usize::from(*b) % left.len().max(1)) {
            out.push(Step::Move(*m));
        }
    }
    if blink {
        let at = random
            .get(moves)
            .map_or(0, |b| usize::from(*b) % (out.len() + 1));
        out.insert(at.min(out.len()), Step::Blink);
    }
    out
}

/// Read a JPEG or PNG picture.
pub fn read_picture(path: &Path) -> Result<RgbImage, Error> {
    image::open(path)
        .map(|i| i.to_rgb8())
        .map_err(|e| Error::Picture(format!("{}: {e}", path.display())))
}

/// Read a picture from bytes (as sent by the app).
pub fn picture_from_bytes(bytes: &[u8]) -> Result<RgbImage, Error> {
    image::load_from_memory(bytes)
        .map(|i| i.to_rgb8())
        .map_err(|e| Error::Picture(e.to_string()))
}

/// The photo of DG2 (JPEG, or JPEG 2000 with the feature `jpeg2000`).
pub fn document_photo(dg2: &[u8]) -> Result<RgbImage, Error> {
    use capita_mrtd::groups::{face_image, ImageFormat};
    let (format, bytes) = face_image(dg2).map_err(|e| Error::Picture(e.to_string()))?;
    match format {
        ImageFormat::Jpeg => picture_from_bytes(bytes),
        ImageFormat::Jpeg2000 => jpeg2000(bytes),
    }
}

/// Decode JPEG 2000 (`hayro-jpeg2000`, pure Rust).
#[cfg(feature = "jpeg2000")]
pub fn jpeg2000(bytes: &[u8]) -> Result<RgbImage, Error> {
    use hayro_jpeg2000::{ColorSpace, DecodeSettings, DecoderContext, Image};
    let bad = |e: &dyn std::fmt::Debug| Error::Picture(format!("JPEG 2000: {e:?}"));
    let image = Image::new(bytes, &DecodeSettings::default()).map_err(|e| bad(&e))?;
    let (w, h) = (image.width(), image.height());
    let channels = usize::from(image.color_space().num_channels());
    let gray = matches!(image.color_space(), ColorSpace::Gray);
    let alpha = usize::from(image.has_alpha());
    let mut ctx = DecoderContext::default();
    let data = image.decode(&mut ctx).map_err(|e| bad(&e))?.data_u8();
    let step = channels + alpha;
    let pixels = usize::try_from(u64::from(w) * u64::from(h)).map_err(|e| bad(&e))?;
    if !(gray || channels == 3) || data.len() != pixels * step {
        return Err(Error::Picture("JPEG 2000: neither grey nor RGB".into()));
    }
    let rgb: Vec<u8> = data
        .chunks_exact(step)
        .flat_map(|p| {
            let (r, g, b) = match p {
                [v, ..] if gray => (*v, *v, *v),
                [r, g, b, ..] => (*r, *g, *b),
                _ => (0, 0, 0),
            };
            [r, g, b]
        })
        .collect();
    RgbImage::from_raw(w, h, rgb).ok_or_else(|| Error::Picture("JPEG 2000: size".into()))
}

/// Without the feature `jpeg2000`: refused.
#[cfg(not(feature = "jpeg2000"))]
pub fn jpeg2000(_bytes: &[u8]) -> Result<RgbImage, Error> {
    Err(Error::Picture(
        "JPEG 2000: built without the feature jpeg2000".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed() -> Outcome {
        Outcome {
            frames: 12,
            fault: 0,
            likeness: Some(0.5),
            depth: Some(0.2),
            blink_seen: true,
        }
    }

    #[test]
    fn the_judge_applies_the_rules_in_order() {
        let s = Settings::default();
        let steps = [Step::Move(Pose::Left), Step::Blink];
        assert_eq!(
            judge(&passed(), &s, &steps),
            Ok(Judged {
                likeness: 0.5,
                depth: Some(0.2)
            })
        );
        let with = |f: &dyn Fn(&mut Outcome)| {
            let mut o = passed();
            f(&mut o);
            judge(&o, &s, &steps)
        };
        assert_eq!(with(&|o| o.frames = 3), Err(Refusal::FrameCount));
        assert_eq!(with(&|o| o.frames = 61), Err(Refusal::FrameCount));
        assert_eq!(
            with(&|o| o.fault = outcome::DOCUMENT_PHOTO),
            Err(Refusal::DocumentPhoto)
        );
        assert_eq!(
            with(&|o| o.fault = 5),
            Err(Refusal::NotLive(Fault::WrongMoves))
        );
        assert_eq!(
            with(&|o| o.blink_seen = false),
            Err(Refusal::NotLive(Fault::NoBlink))
        );
        assert_eq!(
            with(&|o| o.depth = Some(0.01)),
            Err(Refusal::Flat { depth: Some(0.01) })
        );
        assert_eq!(
            with(&|o| o.depth = None),
            Err(Refusal::Flat { depth: None })
        );
        assert_eq!(
            with(&|o| o.likeness = Some(0.2)),
            Err(Refusal::NotSamePerson { likeness: 0.2 })
        );
        assert_eq!(
            with(&|o| o.likeness = Some(f32::NAN)),
            Err(Refusal::NotSamePerson { likeness: -1.0 })
        );
        // without blink step and passive check, those numbers do not count
        let lenient = Settings {
            depth_min: None,
            ..Settings::default()
        };
        let mut o = passed();
        o.blink_seen = false;
        o.depth = None;
        assert!(judge(&o, &lenient, &[Step::Move(Pose::Up)]).is_ok());
    }

    #[test]
    fn challenges_have_their_moves_and_one_blink() {
        for seed in 0u8..=255 {
            let random = [
                seed,
                seed.wrapping_mul(7),
                seed.wrapping_add(3),
                seed ^ 0x5a,
            ];
            let steps = steps_from(&random, 3, true);
            assert_eq!(steps.len(), 4);
            assert_eq!(steps.iter().filter(|s| **s == Step::Blink).count(), 1);
            let moves: Vec<Step> = steps
                .iter()
                .copied()
                .filter(|s| *s != Step::Blink)
                .collect();
            assert!(moves.windows(2).all(|w| w.first() != w.get(1)));
            assert!(!steps.contains(&Step::Move(Pose::Straight)));
            assert_eq!(steps_from(&random, 2, false).len(), 2);
        }
        // every place of the blink occurs
        let places: std::collections::BTreeSet<usize> = (0u8..=255)
            .filter_map(|b| {
                steps_from(&[1, 2, b], 2, true)
                    .iter()
                    .position(|s| *s == Step::Blink)
            })
            .collect();
        assert_eq!(places.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
    }
}
