// SPDX-License-Identifier: AGPL-3.0-only
//! The doors for the apps' own languages: Swift through C, Java through JNI.
//! The library gives numbers, never pointers to what it holds: a number that
//! is wrong or over does nothing.
//!
//! The only place with `unsafe`: names for the linker, and copying bytes the
//! caller points at.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::desk::lock;
use crate::{PhoneNet, Setup};

static LINES: Mutex<(u64, BTreeMap<u64, Arc<PhoneNet>>)> = Mutex::new((0, BTreeMap::new()));

/// Nothing falls over into the app.
fn guarded<T: Default>(f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_default()
}

fn line(number: u64) -> Option<Arc<PhoneNet>> {
    lock(&LINES).1.get(&number).cloned()
}

/// Starts a line; 0 if that is not possible.
fn start(dir: Option<PathBuf>) -> u64 {
    guarded(|| {
        let setup = Setup {
            dir,
            ..Setup::default()
        };
        let Ok(new) = PhoneNet::start(setup) else {
            return 0;
        };
        let mut lines = lock(&LINES);
        lines.0 = lines.0.saturating_add(1);
        let number = lines.0;
        lines.1.insert(number, Arc::new(new));
        number
    })
}

fn stop(number: u64) {
    guarded(|| {
        let gone = lock(&LINES).1.remove(&number);
        if let Some(gone) = gone {
            gone.close();
        }
    });
}

/// Swift's door (`capita_phone_net.h`).
pub mod c {
    use super::{guarded, line, start, stop, PathBuf};

    /// # Safety
    /// `bytes` points at `len` readable bytes, or is null.
    unsafe fn copy(bytes: *const u8, len: usize) -> Option<Vec<u8>> {
        if bytes.is_null() || isize::try_from(len).is_err() {
            return None;
        }
        // SAFETY: the caller's word, see above.
        Some(unsafe { core::slice::from_raw_parts(bytes, len) }.to_vec())
    }

    /// Starts a line; `dir`: UTF-8 path of the folder for files (or null).
    ///
    /// # Safety
    /// `dir` points at `len` readable bytes, or is null.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn capita_net_start(dir: *const u8, len: usize) -> u64 {
        // SAFETY: passed on.
        let dir = unsafe { copy(dir, len) }.and_then(|b| String::from_utf8(b).ok());
        start(dir.map(PathBuf::from))
    }

    /// Hands over a batch of the page.
    ///
    /// # Safety
    /// `bytes` points at `len` readable bytes, or is null.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn capita_net_heard(number: u64, bytes: *const u8, len: usize) {
        // SAFETY: passed on.
        let batch = unsafe { copy(bytes, len) };
        guarded(|| {
            if let (Some(line), Some(batch)) = (line(number), batch) {
                line.heard(&batch);
            }
        });
    }

    /// Waits for the next batch for the page and gives it away: the caller
    /// hands it back to [`capita_net_free`]. Null: the line is closed.
    ///
    /// # Safety
    /// `len` points at a writable number.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn capita_net_next(number: u64, len: *mut usize) -> *mut u8 {
        let batch = guarded(|| line(number)?.next());
        let Some(batch) = batch.filter(|_| !len.is_null()) else {
            return core::ptr::null_mut();
        };
        let batch = batch.into_boxed_slice();
        // SAFETY: not null, writable by the caller's word.
        unsafe { len.write(batch.len()) };
        Box::into_raw(batch).cast()
    }

    /// Takes a batch of [`capita_net_next`] back.
    ///
    /// # Safety
    /// Exactly what [`capita_net_next`] gave, once.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn capita_net_free(bytes: *mut u8, len: usize) {
        if !bytes.is_null() {
            // SAFETY: made by `Box::into_raw` of a slice with this length.
            drop(unsafe { Box::from_raw(core::ptr::slice_from_raw_parts_mut(bytes, len)) });
        }
    }

    /// How the phone is connected now.
    #[unsafe(no_mangle)]
    pub extern "C" fn capita_net_state(number: u64, wifi: bool, power: bool) {
        guarded(|| {
            if let Some(line) = line(number) {
                line.state(wifi, power);
            }
        });
    }

    /// The phone has another network now.
    #[unsafe(no_mangle)]
    pub extern "C" fn capita_net_changed(number: u64) {
        guarded(|| {
            if let Some(line) = line(number) {
                line.changed();
            }
        });
    }

    /// Ends a line.
    #[unsafe(no_mangle)]
    pub extern "C" fn capita_net_stop(number: u64) {
        stop(number);
    }
}

/// Java's door (`com.capitamoney.app.CapitaNet`).
#[cfg(target_os = "android")]
mod java {
    use jni::objects::{JByteArray, JClass, JString};
    use jni::sys::{jboolean, jbyteArray, jlong};
    use jni::JNIEnv;

    use super::{guarded, line, start, stop, PathBuf};

    fn number(n: jlong) -> u64 {
        u64::try_from(n).unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_start(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        dir: JString<'_>,
    ) -> jlong {
        let dir: Option<String> = env.get_string(&dir).ok().map(Into::into);
        jlong::try_from(start(dir.map(PathBuf::from))).unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_heard(
        env: JNIEnv<'_>,
        _: JClass<'_>,
        n: jlong,
        batch: JByteArray<'_>,
    ) {
        let batch = env.convert_byte_array(&batch).ok();
        guarded(|| {
            if let (Some(line), Some(batch)) = (line(number(n)), batch) {
                line.heard(&batch);
            }
        });
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_next(
        env: JNIEnv<'_>,
        _: JClass<'_>,
        n: jlong,
    ) -> jbyteArray {
        let batch = guarded(|| line(number(n))?.next());
        batch
            .and_then(|b| env.byte_array_from_slice(&b).ok())
            .map_or(core::ptr::null_mut(), |a| a.into_raw())
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_state(
        _: JNIEnv<'_>,
        _: JClass<'_>,
        n: jlong,
        wifi: jboolean,
        power: jboolean,
    ) {
        guarded(|| {
            if let Some(line) = line(number(n)) {
                line.state(wifi != 0, power != 0);
            }
        });
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_changed(
        _: JNIEnv<'_>,
        _: JClass<'_>,
        n: jlong,
    ) {
        guarded(|| {
            if let Some(line) = line(number(n)) {
                line.changed();
            }
        });
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_capitamoney_app_CapitaNet_stop(
        _: JNIEnv<'_>,
        _: JClass<'_>,
        n: jlong,
    ) {
        stop(number(n));
    }
}
