// SPDX-License-Identifier: AGPL-3.0-only
//! The shipped model says to a drawn pattern what the original said before
//! its weights were made small (tools/picture-model/make.py).

use capita_picture::{run, Model, Words, SIDE};

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/features/market/");
fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FOLDER}{name}")).unwrap()
}
/// The same picture as `pattern()` in make.py.
fn pattern() -> Vec<u8> {
    let mut out = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let blue = if (x / 28 + y / 28) % 2 == 1 { 255 } else { 40 };
            out.extend([
                ((x * 7 + y * 3) % 256) as u8,
                ((x * y / 16) % 256) as u8,
                blue,
                255,
            ]);
        }
    }
    out
}

#[test]
fn the_small_model_sees_what_the_original_sees() {
    let mut model = Model::read(file("picture.model")).unwrap();
    let ours = model.look(&pattern()).unwrap();
    let theirs: Vec<f32> = include_bytes!("pattern.bin")
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let near: f32 = ours.iter().zip(&theirs).map(|(a, b)| a * b).sum();
    assert!(near > 0.99, "only {near} alike");
    assert!(model.look(&pattern()[4..]).is_err());

    let words = Words::read(&file("picture.words")).unwrap();
    let found = words.nearest(&ours, 5);
    assert_eq!(found.len(), 5);
    assert!(found.windows(2).all(|w| w[0].1 >= w[1].1));
    assert!(words.list().iter().any(|w| w.name == "Kettle"));
}

#[test]
fn the_doors_answer_and_refuse() {
    assert!(run(2, pattern()).is_none(), "nothing loaded yet");
    assert!(run(0, b"no model".to_vec()).is_none());
    assert!(run(0, file("picture.model")).is_some());
    assert!(run(1, file("picture.words")).is_some());
    assert_eq!(run(2, pattern()).unwrap().len(), 12 * 8);
    assert!(run(2, vec![0; 5]).is_none());
    assert!(run(9, Vec::new()).is_none());
}
