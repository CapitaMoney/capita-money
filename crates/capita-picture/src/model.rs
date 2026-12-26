// SPDX-License-Identifier: AGPL-3.0-only
//! The model itself: reading the file, and one picture on its way through.

/// Points along each side of the picture the model looks at.
pub const SIDE: usize = 224;
/// Points along each side of one patch.
const PATCH: usize = 16;
/// Patches of a picture, and one place more that gathers what was seen.
const PLACES: usize = (SIDE / PATCH) * (SIDE / PATCH) + 1;
/// Numbers a place holds.
const WIDE: usize = 256;
/// Numbers inside the thinking step.
const INNER: usize = 1024;
/// Heads that look around side by side.
const HEADS: usize = 4;
/// Layers one after the other.
const LAYERS: usize = 10;
/// Numbers a picture or a word is described by.
const OUT: usize = 512;
/// The first bytes of the two files.
const MODEL_MARK: &[u8; 4] = b"CPM1";
const WORDS_MARK: &[u8; 4] = b"CPW1";
/// Mean and spread of the colours the model was trained with.
const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
const SPREAD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];

/// A file or a picture that is not what it should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault;

/// Reads a file from its start to its end.
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Fault> {
        if self.0.len() < n {
            return Err(Fault);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn numbers(&mut self, n: usize) -> Result<Vec<f32>, Fault> {
        let all: Vec<f32> = self
            .take(n * 4)?
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        if all.iter().all(|x| x.is_finite()) {
            Ok(all)
        } else {
            Err(Fault)
        }
    }
    fn small(&mut self, n: usize) -> Result<Vec<i8>, Fault> {
        Ok(self.take(n)?.iter().map(|b| *b as i8).collect())
    }
}

/// A matrix: whole numbers, one scale a row.
struct Matrix {
    wide: usize,
    scales: Vec<f32>,
    small: Vec<i8>,
}
impl Matrix {
    fn read(r: &mut Reader<'_>, rows: usize, wide: usize) -> Result<Self, Fault> {
        Ok(Self {
            wide,
            scales: r.numbers(rows)?,
            small: r.small(rows * wide)?,
        })
    }
    fn row(&self, i: usize, into: &mut [f32]) {
        let scale = self.scales[i];
        for (x, s) in into
            .iter_mut()
            .zip(&self.small[i * self.wide..(i + 1) * self.wide])
        {
            *x = f32::from(*s) * scale;
        }
    }
    /// Every place of `x` times this matrix, plus `add`: `out` holds as many
    /// numbers a place as there are rows. Four rows at a time are made into
    /// broken numbers, so that all of them never lie in memory at once.
    fn times(&self, x: &[f32], add: Option<&[f32]>, out: &mut [f32]) {
        let rows = self.scales.len();
        let mut four = vec![0f32; self.wide * 4];
        for first in (0..rows).step_by(4) {
            let count = (rows - first).min(4);
            for k in 0..count {
                self.row(
                    first + k,
                    &mut four[k * self.wide..(k + 1) * self.wide],
                );
            }
            for (from, to) in x.chunks_exact(self.wide).zip(out.chunks_exact_mut(rows)) {
                for k in 0..count {
                    to[first + k] = dot(from, &four[k * self.wide..(k + 1) * self.wide])
                        + add.map_or(0.0, |a| a[first + k]);
                }
            }
        }
    }
}

/// The sum of the products; written so that the compiler does eight at once.
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0f32; 8];
    let (whole_a, whole_b) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f32 = whole_a
        .remainder()
        .iter()
        .zip(whole_b.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in whole_a.zip(whole_b) {
        for k in 0..8 {
            sums[k] += x[k] * y[k];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// A matrix with what is added to its answer.
struct Step(Matrix, Vec<f32>);
impl Step {
    fn read(r: &mut Reader<'_>, rows: usize, wide: usize) -> Result<Self, Fault> {
        Ok(Self(Matrix::read(r, rows, wide)?, r.numbers(rows)?))
    }
    fn run(&self, x: &[f32], out: &mut [f32]) {
        self.0.times(x, Some(&self.1), out);
    }
}

/// Brings the numbers of a place to one size.
struct Level(Vec<f32>, Vec<f32>);
impl Level {
    fn read(r: &mut Reader<'_>) -> Result<Self, Fault> {
        Ok(Self(r.numbers(WIDE)?, r.numbers(WIDE)?))
    }
    fn run(&self, x: &[f32], out: &mut [f32]) {
        for (from, to) in x.chunks_exact(WIDE).zip(out.chunks_exact_mut(WIDE)) {
            let mean = from.iter().sum::<f32>() / WIDE as f32;
            let spread = from.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / WIDE as f32;
            let scale = 1.0 / (spread + 1e-5).sqrt();
            for (k, v) in from.iter().enumerate() {
                to[k] = (v - mean) * scale * self.0[k] + self.1[k];
            }
        }
    }
}

struct Layer {
    before: Level,
    ask: Step,
    key: Step,
    value: Step,
    gather: Step,
    between: Level,
    wider: Step,
    back: Step,
}

/// The curve between the two matrices of the thinking step (GELU), from a
/// table: x · Φ(x) is 0 far below and x far above.
struct Curve(Vec<f32>);
const CURVE_TO: f32 = 6.0;
const CURVE_STEPS: usize = 256;
impl Curve {
    fn new() -> Self {
        let last = (2.0 * CURVE_TO) as usize * CURVE_STEPS + 1;
        Self(
            (0..=last)
                .map(|i| {
                    let x = f64::from(i as u32) / CURVE_STEPS as f64 - f64::from(CURVE_TO);
                    (x * 0.5 * (1.0 + erf(x / std::f64::consts::SQRT_2))) as f32
                })
                .collect(),
        )
    }
    fn at(&self, x: f32) -> f32 {
        if x >= CURVE_TO {
            return x;
        }
        if x <= -CURVE_TO || x.is_nan() {
            return 0.0;
        }
        let place = (x + CURVE_TO) * CURVE_STEPS as f32;
        let i = place as usize;
        self.0[i] + (self.0[i + 1] - self.0[i]) * (place - i as f32)
    }
}
/// The error function (Abramowitz and Stegun 7.1.26, off by at most 1.5e-7).
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let sum = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    (1.0 - sum * (-x * x).exp()).copysign(x)
}

/// The picture half of the model.
pub struct Model {
    gathering: Vec<f32>,
    places: Matrix,
    patches: Matrix,
    first: Level,
    layers: Vec<Layer>,
    last: Level,
    out: Matrix,
    curve: Curve,
}

impl Model {
    /// Reads the file made by `tools/picture-model/make.py`.
    pub fn read(file: Vec<u8>) -> Result<Self, Fault> {
        let r = &mut Reader(&file);
        if r.take(4)? != MODEL_MARK {
            return Err(Fault);
        }
        let model = Self {
            gathering: r.numbers(WIDE)?,
            places: Matrix::read(r, PLACES, WIDE)?,
            patches: Matrix::read(r, WIDE, 3 * PATCH * PATCH)?,
            first: Level::read(r)?,
            layers: (0..LAYERS)
                .map(|_| {
                    Ok(Layer {
                        before: Level::read(r)?,
                        ask: Step::read(r, WIDE, WIDE)?,
                        key: Step::read(r, WIDE, WIDE)?,
                        value: Step::read(r, WIDE, WIDE)?,
                        gather: Step::read(r, WIDE, WIDE)?,
                        between: Level::read(r)?,
                        wider: Step::read(r, INNER, WIDE)?,
                        back: Step::read(r, WIDE, INNER)?,
                    })
                })
                .collect::<Result<_, Fault>>()?,
            last: Level::read(r)?,
            out: Matrix::read(r, OUT, WIDE)?,
            curve: Curve::new(),
        };
        if r.0.is_empty() {
            Ok(model)
        } else {
            Err(Fault)
        }
    }

    /// 512 numbers, of length one, for a picture of [`SIDE`] × [`SIDE`]
    /// points (red, green, blue, unused; as a canvas gives them).
    pub fn look(&mut self, rgba: &[u8]) -> Result<Vec<f32>, Fault> {
        if rgba.len() != SIDE * SIDE * 4 {
            return Err(Fault);
        }
        let mut x = vec![0f32; PLACES * WIDE];
        self.lay_out(rgba, &mut x);
        let mut level = vec![0f32; PLACES * WIDE];
        self.first.run(&x, &mut level);
        std::mem::swap(&mut x, &mut level);
        let mut inner = vec![0f32; PLACES * INNER];
        let mut answer = vec![0f32; PLACES * WIDE];
        for layer in &self.layers {
            layer.before.run(&x, &mut level);
            look_around(layer, &level, &mut answer);
            add(&mut x, &answer);
            layer.between.run(&x, &mut level);
            layer.wider.run(&level, &mut inner);
            for v in &mut inner {
                *v = self.curve.at(*v);
            }
            layer.back.run(&inner, &mut answer);
            add(&mut x, &answer);
        }
        let mut gathered = vec![0f32; WIDE];
        self.last.run(&x[..WIDE], &mut gathered);
        let mut out = vec![0f32; OUT];
        self.out.times(&gathered, None, &mut out);
        let long = dot(&out, &out).sqrt();
        if !(long.is_finite() && long > 0.0) {
            return Err(Fault);
        }
        for v in &mut out {
            *v /= long;
        }
        Ok(out)
    }

    /// The picture as patches, each with its place; before them the place
    /// that gathers.
    fn lay_out(&self, rgba: &[u8], x: &mut [f32]) {
        let across = SIDE / PATCH;
        let mut patches = vec![0f32; (PLACES - 1) * 3 * PATCH * PATCH];
        for (p, patch) in patches.chunks_exact_mut(3 * PATCH * PATCH).enumerate() {
            let (left, top) = ((p % across) * PATCH, (p / across) * PATCH);
            for (i, v) in patch.iter_mut().enumerate() {
                let (colour, at) = (i / (PATCH * PATCH), i % (PATCH * PATCH));
                let point = (top + at / PATCH) * SIDE + left + at % PATCH;
                *v = (f32::from(rgba[point * 4 + colour]) / 255.0 - MEAN[colour]) / SPREAD[colour];
            }
        }
        x[..WIDE].copy_from_slice(&self.gathering);
        self.patches.times(&patches, None, &mut x[WIDE..]);
        let mut place = vec![0f32; WIDE];
        for (i, here) in x.chunks_exact_mut(WIDE).enumerate() {
            self.places.row(i, &mut place);
            add(here, &place);
        }
    }
}

fn add(to: &mut [f32], what: &[f32]) {
    for (a, b) in to.iter_mut().zip(what) {
        *a += b;
    }
}

/// Every place asks all others, and takes from each as much as it answers to.
fn look_around(layer: &Layer, x: &[f32], out: &mut [f32]) {
    const PART: usize = WIDE / HEADS;
    let [mut ask, mut key, mut value, mut sum] = [(); 4].map(|()| vec![0f32; PLACES * WIDE]);
    layer.ask.run(x, &mut ask);
    layer.key.run(x, &mut key);
    layer.value.run(x, &mut value);
    let scale = 1.0 / (PART as f32).sqrt();
    let mut much = [0f32; PLACES];
    for head in 0..HEADS {
        let piece = |all: &'_ [f32], place: usize| -> [f32; PART] {
            let at = place * WIDE + head * PART;
            let mut out = [0f32; PART];
            out.copy_from_slice(&all[at..at + PART]);
            out
        };
        let keys: Vec<[f32; PART]> = (0..PLACES).map(|p| piece(&key, p)).collect();
        let values: Vec<[f32; PART]> = (0..PLACES).map(|p| piece(&value, p)).collect();
        for place in 0..PLACES {
            let asked = piece(&ask, place);
            let mut most = f32::MIN;
            for (m, k) in much.iter_mut().zip(&keys) {
                *m = dot(&asked, k) * scale;
                most = most.max(*m);
            }
            let mut all = 0.0;
            for m in &mut much {
                *m = (*m - most).exp();
                all += *m;
            }
            let mut taken = [0f32; PART];
            for (m, v) in much.iter().zip(&values) {
                let share = m / all;
                for k in 0..PART {
                    taken[k] += share * v[k];
                }
            }
            let at = place * WIDE + head * PART;
            sum[at..at + PART].copy_from_slice(&taken);
        }
    }
    layer.gather.run(&sum, out);
}

/// A word as the words' file has it: its category (`names.js`) and itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The code of the category in the market.
    pub category: u8,
    /// The word, in English.
    pub name: String,
}

/// The words, each with its 512 numbers.
pub struct Words {
    list: Vec<Word>,
    near: Matrix,
    sharp: f32,
}
impl Words {
    /// Reads the file made by `tools/picture-model/make.py`.
    pub fn read(file: &[u8]) -> Result<Self, Fault> {
        let r = &mut Reader(file);
        if r.take(4)? != WORDS_MARK {
            return Err(Fault);
        }
        let head = r.take(2)?;
        let count = usize::from(u16::from_le_bytes([head[0], head[1]]));
        let sharp = r.numbers(1)?[0];
        let list = (0..count)
            .map(|_| {
                let head = r.take(2)?;
                let name = std::str::from_utf8(r.take(usize::from(head[1]))?).map_err(|_| Fault)?;
                Ok(Word {
                    category: head[0],
                    name: name.to_owned(),
                })
            })
            .collect::<Result<Vec<_>, Fault>>()?;
        let near = Matrix::read(r, count, OUT)?;
        if r.0.is_empty() && count > 0 {
            Ok(Self { list, near, sharp })
        } else {
            Err(Fault)
        }
    }
    /// The words, in the order [`Words::nearest`] numbers them.
    pub fn list(&self) -> &[Word] {
        &self.list
    }
    /// The `most` words nearest to a picture, with how sure the model is
    /// among all of them (0 to 1), the surest first.
    pub fn nearest(&self, picture: &[f32], most: usize) -> Vec<(usize, f32)> {
        let mut near = vec![0f32; self.list.len()];
        self.near.times(picture, None, &mut near);
        let top = near.iter().copied().fold(f32::MIN, f32::max);
        let shares: Vec<f32> = near.iter().map(|n| ((n - top) * self.sharp).exp()).collect();
        let all: f32 = shares.iter().sum();
        let mut out: Vec<(usize, f32)> = shares.iter().map(|s| s / all).enumerate().collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(most);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_gelu() {
        let c = Curve::new();
        for (x, y) in [
            (0.0, 0.0),
            (1.0, 0.841_344_7),
            (-1.0, -0.158_655_25),
            (0.37, 0.238_394_2),
            (-2.5, -0.015_524_2),
            (9.0, 9.0),
            (-9.0, 0.0),
        ] {
            assert!((c.at(x) - y).abs() < 2e-5, "{x}: {} not {y}", c.at(x));
        }
        assert_eq!(c.at(f32::NAN), 0.0);
        assert!(c.at(5.999_999_5).is_finite());
    }

    #[test]
    fn a_wrong_file_or_picture_is_refused() {
        assert!(Model::read(b"CPM1".to_vec()).is_err());
        assert!(Model::read(Vec::new()).is_err());
        assert!(Words::read(b"CPW1\x00\x00").is_err());
        assert!(Words::read(b"no").is_err());
    }
}
