//! C exports: `include/tinyasr_ffi.h`, which holds the caller's side of every contract. The browser build exports
//! the same functions, plus `tasr_alloc` / `tasr_dealloc`.
//!
//! Every function catches panics, checks its pointers and lengths, and answers a [`Status`] number. Handles may move
//! between threads: nothing behind them is tied to one (tinyasr keeps no thread-local state between calls).
// one contract for all, in the header; C has no default arguments
#![allow(clippy::missing_safety_doc, clippy::too_many_arguments)]

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::engine::{Engine, Error, LiveSession, MAX_SAMPLES, Result, Status, VadStream};

/// Version of this C API. Raised when a signature or a meaning changes.
const ABI_VERSION: u32 = 1;

/// Runs `f`; a failure or a caught panic becomes its status, with the reason in `err`.
///
/// # Safety
/// `err` is null or has `err_len` writable bytes.
unsafe fn guard(err: *mut c_char, err_len: usize, f: impl FnOnce() -> Result<()>) -> i32 {
    let e = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => Error::new(Status::Ok, ""),
        Ok(Err(e)) => e,
        Err(payload) => Error::panicked(&*payload),
    };
    if !err.is_null() && err_len > 0 {
        let mut n = e.message.len().min(err_len - 1);
        while !e.message.is_char_boundary(n) {
            n -= 1;
        }
        // SAFETY: n + 1 <= err_len.
        unsafe {
            std::ptr::copy_nonoverlapping(e.message.as_ptr(), err.cast::<u8>(), n);
            *err.add(n) = 0;
        }
    }
    e.status as i32
}

/// # Safety: `p` is null or a live handle from this library.
unsafe fn handle<'a, T>(p: *const T) -> Result<&'a T> {
    unsafe { p.as_ref() }.ok_or_else(|| Error::null("the handle"))
}

/// Takes ownership back and drops it. Null does nothing.
/// # Safety: `p` is null or came from `Box::into_raw`, and is not used again.
unsafe fn free<T>(p: *mut T) {
    if !p.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(p) })));
    }
}

/// The out-pointer, with null written to it, so a failure never leaves it undefined.
/// # Safety: `out` is null or points to a writable pointer.
unsafe fn out<'a, T>(out: *mut *mut T) -> Result<&'a mut *mut T> {
    let out = unsafe { out.as_mut() }.ok_or_else(|| Error::null("the output pointer"))?;
    *out = std::ptr::null_mut();
    Ok(out)
}

/// # Safety: `p` is null or a NUL-terminated string.
unsafe fn text<'a>(p: *const c_char, what: &str) -> Result<&'a str> {
    if p.is_null() {
        return Err(Error::null(what));
    }
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .map_err(|_| Error::new(Status::BadArgument, format!("{what} is not UTF-8")))
}

/// A model file's bytes.
/// # Safety: `p` is null or has `n` bytes.
unsafe fn file<'a>(p: *const u8, n: usize, what: &str) -> Result<&'a [u8]> {
    if p.is_null() {
        return Err(Error::null(what));
    }
    if n == 0 || n > isize::MAX as usize {
        return Err(Error::new(Status::BadLength, format!("{what}: {n} bytes")));
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

/// Audio. No samples are allowed, from any pointer (Swift gives null for an empty array).
/// # Safety: `p` is null or has `n` floats.
unsafe fn samples<'a>(p: *const f32, n: usize) -> Result<&'a [f32]> {
    if n == 0 {
        return Ok(&[]);
    }
    if p.is_null() {
        return Err(Error::null("the audio"));
    }
    if !p.is_aligned() {
        return Err(Error::new(
            Status::BadArgument,
            "the audio is not aligned to 4 bytes",
        ));
    }
    if n > MAX_SAMPLES {
        return Err(Error::new(
            Status::BadLength,
            format!("{n} samples in one call; the most is {MAX_SAMPLES}"),
        ));
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

fn c_string(s: String) -> Result<*mut c_char> {
    // JSON escapes control characters, so there is no NUL inside
    CString::new(s)
        .map(CString::into_raw)
        .map_err(|_| Error::new(Status::Panicked, "NUL in a result"))
}

#[unsafe(no_mangle)]
pub extern "C" fn tasr_abi_version() -> u32 {
    ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn tasr_status_message(status: i32) -> *const c_char {
    match status {
        0 => c"ok",
        1 => c"a required pointer is null",
        2 => c"bad length",
        3 => c"bad argument",
        4 => c"the model file could not be loaded",
        5 => c"the model does not have this language",
        6 => c"the session is finished",
        7 => c"internal error",
        _ => c"unknown status",
    }
    .as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: from `c_string`, and its length has not changed.
        drop(unsafe { CString::from_raw(s) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_models_load(
    asr: *const u8,
    asr_len: usize,
    vad: *const u8,
    vad_len: usize,
    threads: u32,
    models_out: *mut *mut Engine,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(models_out)?;
            let (asr, vad) = (
                file(asr, asr_len, "the recognizer model")?,
                file(vad, vad_len, "the VAD model")?,
            );
            *out = Box::into_raw(Box::new(Engine::load(asr, vad, threads)?));
            Ok(())
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_models_load_files(
    asr_path: *const c_char,
    vad_path: *const c_char,
    threads: u32,
    models_out: *mut *mut Engine,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(models_out)?;
            let (asr, vad) = (
                text(asr_path, "the recognizer path")?,
                text(vad_path, "the VAD path")?,
            );
            *out = Box::into_raw(Box::new(Engine::load_files(asr, vad, threads)?));
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_models_free(models: *mut Engine) {
    unsafe { free(models) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_models_languages(
    models: *const Engine,
    json_out: *mut *mut c_char,
) -> i32 {
    unsafe {
        guard(std::ptr::null_mut(), 0, || {
            let out = out(json_out)?;
            *out = c_string(handle(models)?.languages_json())?;
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_transcribe(
    models: *const Engine,
    lang: *const c_char,
    beam: u32,
    pcm: *const f32,
    n: usize,
    words_out: *mut *mut c_char,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(words_out)?;
            *out = c_string(handle(models)?.transcribe(
                text(lang, "the language")?,
                beam,
                samples(pcm, n)?,
            )?)?;
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_session_new(
    models: *const Engine,
    lang: *const c_char,
    beam: u32,
    low_cpu: i32,
    session_out: *mut *mut LiveSession,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(session_out)?;
            let session = LiveSession::new(
                handle(models)?,
                text(lang, "the language")?,
                beam,
                low_cpu != 0,
            )?;
            *out = Box::into_raw(Box::new(session));
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_session_push(
    session: *const LiveSession,
    pcm: *const f32,
    n: usize,
    events_out: *mut *mut c_char,
) -> i32 {
    unsafe {
        guard(std::ptr::null_mut(), 0, || {
            let out = out(events_out)?;
            *out = c_string(handle(session)?.push(samples(pcm, n)?)?)?;
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_session_finish(
    session: *const LiveSession,
    events_out: *mut *mut c_char,
) -> i32 {
    unsafe {
        guard(std::ptr::null_mut(), 0, || {
            let out = out(events_out)?;
            *out = c_string(handle(session)?.finish()?)?;
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_session_free(session: *mut LiveSession) {
    unsafe { free(session) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_vad_new(
    vad: *const u8,
    vad_len: usize,
    vad_out: *mut *mut VadStream,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(vad_out)?;
            *out = Box::into_raw(Box::new(VadStream::load(file(
                vad,
                vad_len,
                "the VAD model",
            )?)?));
            Ok(())
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_vad_new_file(
    vad_path: *const c_char,
    vad_out: *mut *mut VadStream,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    unsafe {
        guard(err, err_len, || {
            let out = out(vad_out)?;
            *out = Box::into_raw(Box::new(VadStream::load_file(text(
                vad_path,
                "the VAD path",
            )?)?));
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_vad_step(
    vad: *const VadStream,
    pcm: *const f32,
    n: usize,
    prob_out: *mut f32,
) -> i32 {
    unsafe {
        guard(std::ptr::null_mut(), 0, || {
            let prob = prob_out
                .as_mut()
                .ok_or_else(|| Error::null("the output pointer"))?;
            *prob = 0.0;
            *prob = handle(vad)?.step(samples(pcm, n)?)?;
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_vad_reset(vad: *const VadStream) -> i32 {
    unsafe {
        guard(std::ptr::null_mut(), 0, || {
            handle(vad)?.reset();
            Ok(())
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_vad_free(vad: *mut VadStream) {
    unsafe { free(vad) }
}

/// Memory JavaScript can fill: model bytes, audio, strings. 16-byte aligned; null for 0 bytes or when out of memory.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn tasr_alloc(n: usize) -> *mut u8 {
    match std::alloc::Layout::from_size_align(n, 16) {
        // SAFETY: the size is not zero.
        Ok(l) if n > 0 => unsafe { std::alloc::alloc(l) },
        _ => std::ptr::null_mut(),
    }
}

/// `n`: the size it was allocated with. Null does nothing.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tasr_dealloc(p: *mut u8, n: usize) {
    if let (false, Ok(l)) = (p.is_null(), std::alloc::Layout::from_size_align(n, 16)) {
        // SAFETY: from `tasr_alloc(n)`.
        unsafe { std::alloc::dealloc(p, l) }
    }
}
