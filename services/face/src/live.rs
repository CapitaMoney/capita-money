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

//! Liveness by challenge: the service names a random order of head
//! movements; the app films the person doing them; the service checks the
//! frames. A printed photo or a still on a screen cannot turn its head.
//!
//! Pose is read from the five landmarks alone, no extra model:
//! - turn (yaw) = sideways offset of the nose tip from the middle of the
//!   eyes, in eye distances;
//! - nod (pitch) = height of the nose between eyes and mouth, compared with
//!   the first frame that looks straight ahead.
//!
//! Frames are taken as the camera sees them, not mirrored: when the person
//! turns to their own left, the nose moves to the right of the picture.
//!
//! A challenge may also hold one "close your eyes" step ([`Step::Blink`],
//! ADR 0038): a frame looking ahead with the eyes closed, measured by
//! [`crate::eyes`] against the person's own open eyes; the straight looks
//! around it must then show the eyes open.

use crate::detect::Face;
use crate::embed::Print;
use crate::Point;

/// A head position asked for or seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    /// Looking at the camera.
    Straight,
    /// Head turned to the person's own left.
    Left,
    /// Head turned to the person's own right.
    Right,
    /// Chin up.
    Up,
    /// Chin down.
    Down,
}

impl Pose {
    /// Word used in challenges and on the command line.
    pub fn word(self) -> &'static str {
        match self {
            Pose::Straight => "straight",
            Pose::Left => "left",
            Pose::Right => "right",
            Pose::Up => "up",
            Pose::Down => "down",
        }
    }
    /// Pose from its word.
    pub fn from_word(w: &str) -> Option<Pose> {
        [
            Pose::Straight,
            Pose::Left,
            Pose::Right,
            Pose::Up,
            Pose::Down,
        ]
        .into_iter()
        .find(|p| p.word() == w)
    }
}

/// The movements that can be asked for.
pub const MOVES: [Pose; 4] = [Pose::Left, Pose::Right, Pose::Up, Pose::Down];

/// One step of a challenge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A head movement (never [`Pose::Straight`]).
    Move(Pose),
    /// Close the eyes, looking ahead.
    Blink,
}

impl Step {
    /// Word used in challenges: the movement's, or `blink`.
    pub fn word(self) -> &'static str {
        match self {
            Step::Move(p) => p.word(),
            Step::Blink => "blink",
        }
    }
    /// Step from its word; `straight` is no step.
    pub fn from_word(w: &str) -> Option<Step> {
        if w == "blink" {
            return Some(Step::Blink);
        }
        Pose::from_word(w)
            .filter(|p| *p != Pose::Straight)
            .map(Step::Move)
    }
    /// The words of `steps` joined by `,` – as signed in the request
    /// digest (ADR 0038).
    pub fn words(steps: &[Step]) -> String {
        steps.iter().map(|s| s.word()).collect::<Vec<_>>().join(",")
    }
    /// Steps from words joined by `,`; `None` if one is unknown.
    pub fn parse(words: &str) -> Option<Vec<Step>> {
        if words.trim().is_empty() {
            return Some(Vec::new());
        }
        words
            .split(',')
            .map(|w| Step::from_word(w.trim()))
            .collect()
    }
}

/// Limits of the challenge. Technical values (ADR 0017), not rules.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Turn counted as left/right from this many eye distances.
    pub turn: f32,
    /// Straight only below this turn.
    pub straight_turn: f32,
    /// Nod counted as up/down from this change of the nose height.
    pub nod: f32,
    /// Straight only below this change of the nose height.
    pub straight_nod: f32,
    /// Smallest eye distance in pixels (face too far or too small below).
    pub min_eye_px: f32,
    /// Largest move of the face between two frames, in eye distances.
    pub max_jump: f32,
    /// Largest change of the face size between two frames (factor).
    pub max_zoom: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            turn: 0.25,
            straight_turn: 0.12,
            nod: 0.12,
            straight_nod: 0.07,
            min_eye_px: 30.0,
            max_jump: 1.5,
            max_zoom: 1.5,
        }
    }
}

/// Why frames were not accepted.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// Frame `n` (from 0) shows no face.
    NoFace(usize),
    /// Frame `n` shows more than one face.
    SeveralFaces(usize),
    /// Frame `n`: face too small.
    TooSmall(usize),
    /// Between frame `n − 1` and `n` the face jumped or changed size: not one take.
    Jump(usize),
    /// The movements asked for were not seen, in this order, between two straight looks.
    WrongMoves,
    /// The movements were seen, the closed eyes asked for were not.
    NoBlink,
}

impl Fault {
    /// Its number in the outcome a phone signs (ADR 0038): 1 no face, 2
    /// several faces, 3 too small, 4 not one take, 5 movements not seen,
    /// 6 no blink.
    pub fn code(&self) -> u8 {
        match self {
            Fault::NoFace(_) => 1,
            Fault::SeveralFaces(_) => 2,
            Fault::TooSmall(_) => 3,
            Fault::Jump(_) => 4,
            Fault::WrongMoves => 5,
            Fault::NoBlink => 6,
        }
    }
    /// The fault of a number (frame numbers are not in the outcome: 0).
    pub fn from_code(code: u8) -> Option<Fault> {
        Some(match code {
            1 => Fault::NoFace(0),
            2 => Fault::SeveralFaces(0),
            3 => Fault::TooSmall(0),
            4 => Fault::Jump(0),
            5 => Fault::WrongMoves,
            6 => Fault::NoBlink,
            _ => return None,
        })
    }
}

/// Turn and nose height of a face.
pub fn angles(f: &Face) -> (f32, f32) {
    let [el, er, nose, ml, mr] = f.landmarks;
    let eyes = Point {
        x: (el.x + er.x) / 2.0,
        y: (el.y + er.y) / 2.0,
    };
    let mouth_y = (ml.y + mr.y) / 2.0;
    let d = f.eye_distance().max(f32::EPSILON);
    let turn = (nose.x - eyes.x) / d;
    let span = mouth_y - eyes.y;
    let height = if span.abs() <= f32::EPSILON {
        0.0
    } else {
        (nose.y - eyes.y) / span
    };
    (turn, height)
}

/// Pose of a face, given the nose height of the person looking straight;
/// `None` = between poses.
pub fn pose(f: &Face, straight_height: f32, l: &Limits) -> Option<Pose> {
    let (turn, height) = angles(f);
    let nod = height - straight_height;
    if turn.abs() < l.straight_turn && nod.abs() < l.straight_nod {
        return Some(Pose::Straight);
    }
    if turn.abs() >= l.turn && turn.abs() >= nod.abs() {
        // nose to the right of the picture = the person's left
        return Some(if turn > 0.0 { Pose::Left } else { Pose::Right });
    }
    if nod.abs() >= l.nod && turn.abs() < l.turn {
        return Some(if nod < 0.0 { Pose::Up } else { Pose::Down });
    }
    None
}

/// What the frames showed, once accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    /// Frame (from 0) of the first straight look.
    pub first: usize,
    /// Frame of the last straight look, after all movements.
    pub last: usize,
    /// Frame of each movement asked for, in order.
    pub moves: Vec<usize>,
    /// Frame of the closed eyes, if asked for.
    pub blink: Option<usize>,
}

/// Check one take of head movements only: `faces[n]` = all faces found in
/// frame `n`.
pub fn check(faces: &[Vec<Face>], asked: &[Pose], l: &Limits) -> Result<Take, Fault> {
    let steps: Vec<Step> = asked
        .iter()
        .filter(|p| **p != Pose::Straight)
        .map(|p| Step::Move(*p))
        .collect();
    check_steps(faces, &[], &steps, l, 0.0)
}

/// What one straight look, movement or blink of the expected sequence is.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    Straight,
    Move(Pose),
    Blink,
}

/// Check one take: `faces[n]` = all faces found in frame `n`; `eyes[n]` =
/// the openness of the eyes in frame `n` ([`crate::eyes::openness`], only
/// needed when `asked` holds [`Step::Blink`]); eyes count as closed below
/// `blink_share` of the median openness of the straight looks.
pub fn check_steps(
    faces: &[Vec<Face>],
    eyes: &[Option<f32>],
    asked: &[Step],
    l: &Limits,
    blink_share: f32,
) -> Result<Take, Fault> {
    let one = one_face_each(faces, l)?;
    // the first frame looking straight sets the person's own nose height
    let Some(base) = one
        .iter()
        .map(|f| angles(f))
        .find(|(t, _)| t.abs() < l.straight_turn)
        .map(|(_, h)| h)
    else {
        return Err(Fault::WrongMoves);
    };
    let poses: Vec<Option<Pose>> = one.iter().map(|f| pose(f, base, l)).collect();
    let mut want: Vec<Want> = Vec::with_capacity(asked.len() + 2);
    want.push(Want::Straight);
    for s in asked {
        match s {
            Step::Move(Pose::Straight) => {}
            Step::Move(p) => want.push(Want::Move(*p)),
            Step::Blink => want.push(Want::Blink),
        }
    }
    want.push(Want::Straight);
    if !want.contains(&Want::Blink) {
        return follow(&one, &poses, &want, None, base, l).ok_or(Fault::WrongMoves);
    }
    // eyes closed: below the share of the person's own open eyes, the
    // median of the straight looks
    let mut open: Vec<f32> = poses
        .iter()
        .zip(eyes.iter().chain(std::iter::repeat(&None)))
        .filter(|(p, _)| **p == Some(Pose::Straight))
        .filter_map(|(_, e)| *e)
        .filter(|e| e.is_finite())
        .collect();
    open.sort_by(f32::total_cmp);
    let closed: Option<Vec<Option<bool>>> = open.get(open.len() / 2).map(|&median| {
        (0..one.len())
            .map(|n| {
                eyes.get(n)
                    .copied()
                    .flatten()
                    .map(|e| e < blink_share * median)
            })
            .collect()
    });
    if let Some(take) = closed
        .as_deref()
        .and_then(|c| follow(&one, &poses, &want, Some(c), base, l))
    {
        return Ok(take);
    }
    let without: Vec<Want> = want.into_iter().filter(|w| *w != Want::Blink).collect();
    match follow(&one, &poses, &without, None, base, l) {
        Some(_) => Err(Fault::NoBlink),
        None => Err(Fault::WrongMoves),
    }
}

/// One face per frame, big enough, in one take.
fn one_face_each<'a>(faces: &'a [Vec<Face>], l: &Limits) -> Result<Vec<&'a Face>, Fault> {
    let mut one: Vec<&Face> = Vec::with_capacity(faces.len());
    for (n, fs) in faces.iter().enumerate() {
        let f = match fs.as_slice() {
            [] => return Err(Fault::NoFace(n)),
            [f] => f,
            _ => return Err(Fault::SeveralFaces(n)),
        };
        if f.eye_distance() < l.min_eye_px {
            return Err(Fault::TooSmall(n));
        }
        if let Some(prev) = one.last() {
            let (a, b) = (prev.centre(), f.centre());
            let d = prev.eye_distance().max(f32::EPSILON);
            let jump = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt() / d;
            let zoom = f.w.max(f32::EPSILON) / prev.w.max(f32::EPSILON);
            if jump > l.max_jump || zoom > l.max_zoom || zoom < 1.0 / l.max_zoom {
                return Err(Fault::Jump(n));
            }
        }
        one.push(f);
    }
    Ok(one)
}

/// The sequence `want` in the frames, in order, each step at the first
/// frame that shows it. With `closed` (per frame: eyes closed?), a straight
/// look needs open eyes and a blink closed eyes, looking ahead.
fn follow(
    one: &[&Face],
    poses: &[Option<Pose>],
    want: &[Want],
    closed: Option<&[Option<bool>]>,
    base: f32,
    l: &Limits,
) -> Option<Take> {
    let shut = |n: usize| closed.and_then(|c| c.get(n).copied().flatten());
    let mut take = Take {
        first: 0,
        last: 0,
        moves: Vec::new(),
        blink: None,
    };
    let mut k = 0usize;
    for (n, f) in one.iter().enumerate() {
        let Some(&w) = want.get(k) else { break };
        let p = poses.get(n).copied().flatten();
        let fits = match w {
            Want::Straight => p == Some(Pose::Straight) && shut(n) != Some(true),
            Want::Move(m) => p == Some(m),
            Want::Blink => {
                let (turn, height) = angles(f);
                turn.abs() < l.turn && (height - base).abs() < l.nod && shut(n) == Some(true)
            }
        };
        if !fits {
            continue;
        }
        match w {
            Want::Straight if k == 0 => take.first = n,
            Want::Straight => take.last = n,
            Want::Move(_) => take.moves.push(n),
            Want::Blink => take.blink = Some(n),
        }
        k += 1;
    }
    (k == want.len() && want.len() >= 2).then_some(take)
}

/// Lowest likeness of the two straight looks to the document photo.
pub fn likeness(document: &Print, first: &Print, last: &Print) -> f32 {
    document.cosine(first).min(document.cosine(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face 100 px between the eyes; `turn` and `nod` move the nose.
    fn face(turn: f32, nod: f32, dx: f32) -> Vec<Face> {
        let p = |x: f32, y: f32| Point { x: x + dx, y };
        vec![Face {
            x: 50.0 + dx,
            y: 50.0,
            w: 200.0,
            h: 250.0,
            score: 0.9,
            landmarks: [
                p(100.0, 100.0),
                p(200.0, 100.0),
                p(150.0 + 100.0 * turn, 150.0 + 100.0 * nod),
                p(110.0, 200.0),
                p(190.0, 200.0),
            ],
        }]
    }
    fn s() -> Vec<Face> {
        face(0.0, 0.0, 0.0)
    }
    const L: f32 = 0.35; // person's left = nose to picture right

    #[test]
    fn poses_are_read_from_the_landmarks() {
        let l = Limits::default();
        let base = angles(&s()[0]).1;
        assert_eq!(pose(&s()[0], base, &l), Some(Pose::Straight));
        assert_eq!(pose(&face(L, 0.0, 0.0)[0], base, &l), Some(Pose::Left));
        assert_eq!(pose(&face(-L, 0.0, 0.0)[0], base, &l), Some(Pose::Right));
        assert_eq!(pose(&face(0.0, -0.2, 0.0)[0], base, &l), Some(Pose::Up));
        assert_eq!(pose(&face(0.0, 0.2, 0.0)[0], base, &l), Some(Pose::Down));
        assert_eq!(pose(&face(0.18, 0.0, 0.0)[0], base, &l), None);
    }

    #[test]
    fn the_asked_moves_in_order_pass() {
        let frames = vec![
            s(),
            face(0.1, 0.0, 0.0),
            face(L, 0.0, 0.0),
            s(),
            face(-L, 0.0, 0.0),
            face(0.0, 0.0, 0.0),
        ];
        let t = check(&frames, &[Pose::Left, Pose::Right], &Limits::default());
        assert_eq!(
            t,
            Ok(Take {
                first: 0,
                last: 5,
                moves: vec![2, 4],
                blink: None
            })
        );
    }

    #[test]
    fn the_wrong_order_fails() {
        let frames = vec![s(), face(-L, 0.0, 0.0), s(), face(L, 0.0, 0.0), s()];
        assert_eq!(
            check(&frames, &[Pose::Left, Pose::Right], &Limits::default()),
            Err(Fault::WrongMoves)
        );
    }

    #[test]
    fn a_still_photo_fails() {
        let frames = vec![s(); 10];
        assert_eq!(
            check(&frames, &[Pose::Left, Pose::Up], &Limits::default()),
            Err(Fault::WrongMoves)
        );
    }

    #[test]
    fn no_straight_look_at_the_end_fails() {
        let frames = vec![s(), face(L, 0.0, 0.0), face(0.0, 0.2, 0.0)];
        assert_eq!(
            check(&frames, &[Pose::Left, Pose::Down], &Limits::default()),
            Err(Fault::WrongMoves)
        );
    }

    #[test]
    fn faces_missing_doubled_small_or_jumping_fail() {
        let l = Limits::default();
        assert_eq!(
            check(&[s(), vec![]], &[Pose::Left], &l),
            Err(Fault::NoFace(1))
        );
        let mut two = s();
        two.extend(s());
        assert_eq!(
            check(&[two], &[Pose::Left], &l),
            Err(Fault::SeveralFaces(0))
        );
        let mut small = s();
        small[0].landmarks[1].x = 110.0;
        assert_eq!(check(&[small], &[Pose::Left], &l), Err(Fault::TooSmall(0)));
        assert_eq!(
            check(&[s(), face(0.0, 0.0, 400.0)], &[Pose::Left], &l),
            Err(Fault::Jump(1))
        );
    }

    /// Frames with the eyes' openness: `o` = open (8 rows), `c` = closed.
    fn eyes(pattern: &str) -> Vec<Option<f32>> {
        pattern
            .chars()
            .map(|c| match c {
                'o' => Some(8.0),
                'c' => Some(1.0),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn closed_eyes_looking_ahead_pass_the_blink_step() {
        let l = Limits::default();
        let frames = vec![s(), s(), face(L, 0.0, 0.0), s(), s(), s()];
        let steps = [Step::Move(Pose::Left), Step::Blink];
        let t = check_steps(&frames, &eyes("ooocoo"), &steps, &l, 0.6);
        assert_eq!(
            t,
            Ok(Take {
                first: 0,
                last: 4,
                moves: vec![2],
                blink: Some(3)
            })
        );
        // blink first, then the movement
        let steps = [Step::Blink, Step::Move(Pose::Left)];
        let t = check_steps(&frames, &eyes("ocoooo"), &steps, &l, 0.6);
        assert_eq!(t.map(|t| (t.blink, t.moves)), Ok((Some(1), vec![2])));
    }

    #[test]
    fn eyes_never_closed_or_closed_at_the_wrong_time_fail_with_no_blink() {
        let l = Limits::default();
        let frames = vec![s(), face(L, 0.0, 0.0), s(), s()];
        let steps = [Step::Move(Pose::Left), Step::Blink];
        assert_eq!(
            check_steps(&frames, &eyes("oooo"), &steps, &l, 0.6),
            Err(Fault::NoBlink)
        );
        // closed only before the movement: the blink comes after it
        assert_eq!(
            check_steps(&frames, &eyes("cooo"), &steps, &l, 0.6),
            Err(Fault::NoBlink)
        );
        // closed to the end: no straight look with open eyes after it
        assert_eq!(
            check_steps(&frames, &eyes("oocc"), &steps, &l, 0.6),
            Err(Fault::NoBlink)
        );
        // eyes not measurable: no blink, the movements alone still count
        assert_eq!(
            check_steps(&frames, &eyes("...."), &steps, &l, 0.6),
            Err(Fault::NoBlink)
        );
        // and without the movement it is the movement that is missing
        let still = vec![s(), s(), s(), s()];
        assert_eq!(
            check_steps(&still, &eyes("ocoo"), &steps, &l, 0.6),
            Err(Fault::WrongMoves)
        );
    }

    #[test]
    fn a_turned_head_with_closed_eyes_is_no_blink() {
        let l = Limits::default();
        let frames = vec![s(), face(L, 0.0, 0.0), face(L, 0.0, 0.0), s(), s()];
        let steps = [Step::Move(Pose::Left), Step::Blink];
        assert_eq!(
            check_steps(&frames, &eyes("oocoo"), &steps, &l, 0.6),
            Err(Fault::NoBlink)
        );
    }

    #[test]
    fn fault_codes_round_trip() {
        for f in [
            Fault::NoFace(0),
            Fault::SeveralFaces(0),
            Fault::TooSmall(0),
            Fault::Jump(0),
            Fault::WrongMoves,
            Fault::NoBlink,
        ] {
            assert_eq!(Fault::from_code(f.code()), Some(f));
        }
        assert_eq!(Fault::from_code(0), None);
        assert_eq!(Fault::from_code(7), None);
    }

    #[test]
    fn steps_read_and_write_their_words() {
        let steps = [Step::Move(Pose::Up), Step::Blink, Step::Move(Pose::Left)];
        assert_eq!(Step::words(&steps), "up,blink,left");
        assert_eq!(Step::parse("up, blink,left"), Some(steps.to_vec()));
        assert_eq!(Step::parse("up,straight"), None);
        assert_eq!(Step::parse("up,wink"), None);
        assert_eq!(Step::parse(""), Some(vec![]));
    }

    #[test]
    fn words_round_trip() {
        for p in [
            Pose::Straight,
            Pose::Left,
            Pose::Right,
            Pose::Up,
            Pose::Down,
        ] {
            assert_eq!(Pose::from_word(p.word()), Some(p));
        }
        assert_eq!(Pose::from_word("sideways"), None);
    }
}
