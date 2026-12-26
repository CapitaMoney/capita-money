// Capita Money – capita-picture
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

//! # capita-picture
//!
//! Which words go with a photo (ADR 0187)? The picture half of TinyCLIP
//! ViT-8M/16 (Microsoft, MIT, trained on openly licensed photos) turns a
//! picture into 512 numbers; the words people sell things under were turned
//! into the same kind of numbers beforehand (`tools/picture-model`). The
//! nearest words are proposed, nothing more: a person taps the right one.
//! The photo never leaves the phone.
//!
//! The model is a plain transformer: patches of 16 × 16 points, ten layers,
//! each looking around (attention) and thinking (two matrices). It is
//! reckoned here in plain Rust, so that no runtime of several MB has to be
//! shipped; weights are whole numbers from -127 to 127 with one scale a row.
//!
//! In memory the bytes go in and out through `picture_alloc`,
//! `picture_free` and `picture_call`: operation 0 loads the model, 1 the
//! words, 2 looks at a picture (224 × 224 points, red green blue and one
//! byte unused).

#![allow(unsafe_code)]

mod model;

pub use model::{Fault, Model, Word, Words, SIDE};

use std::sync::Mutex;

/// The model and the words, once loaded.
struct Loaded {
    model: Option<Model>,
    words: Option<Words>,
}

static LOADED: Mutex<Loaded> = Mutex::new(Loaded {
    model: None,
    words: None,
});

/// Runs one operation: `Some(answer)` or `None` when something did not hold.
/// The answer to a picture: for each proposed word its place in the list
/// (u32) and how sure the model is, 0 to 1 (f32), little endian, the surest
/// first.
pub fn run(op: u32, bytes: Vec<u8>) -> Option<Vec<u8>> {
    let mut held = LOADED.lock().ok()?;
    match op {
        0 => held.model = Some(Model::read(bytes).ok()?),
        1 => held.words = Some(Words::read(&bytes).ok()?),
        2 => {
            let Loaded { model, words } = &mut *held;
            let found = words
                .as_ref()?
                .nearest(&model.as_mut()?.look(&bytes).ok()?, 12);
            return Some(
                found
                    .iter()
                    .flat_map(|(i, sure)| {
                        let mut pair = (*i as u32).to_le_bytes().to_vec();
                        pair.extend(sure.to_le_bytes());
                        pair
                    })
                    .collect(),
            );
        }
        _ => return None,
    }
    Some(Vec::new())
}

/// Room for `len` bytes, to be filled by the page and handed to
/// [`picture_call`].
#[no_mangle]
pub extern "C" fn picture_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
}

/// Gives back what [`picture_call`] answered.
///
/// # Safety
/// `at` and `len` must be those of one answer, given back once.
#[no_mangle]
pub unsafe extern "C" fn picture_free(at: *mut u8, len: usize) {
    // SAFETY: made by `Box::into_raw` of a slice of this length (see above).
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)) });
}

/// Runs `op` on the bytes at `at` (from [`picture_alloc`], taken over). The
/// answer: its length in the upper half, its place in the lower; all ones
/// when it did not work.
///
/// # Safety
/// `at` and `len` must be those of one [`picture_alloc`], handed over once.
#[no_mangle]
pub unsafe extern "C" fn picture_call(op: u32, at: *mut u8, len: usize) -> u64 {
    // SAFETY: made by `picture_alloc` with this length, and not used again.
    let bytes = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)) }.into_vec();
    match run(op, bytes) {
        Some(answer) => {
            let answer = answer.into_boxed_slice();
            let len = answer.len() as u64;
            (len << 32) | (Box::into_raw(answer) as *mut u8 as usize as u64 & 0xffff_ffff)
        }
        None => u64::MAX,
    }
}
