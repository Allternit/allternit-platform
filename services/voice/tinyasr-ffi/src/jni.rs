//! JNI exports: the native methods of `android/java/com/allternit/tinyasr/Native.java`.
//!
//! The Java classes own the handles: they pass 0 never, free once, and hold a lock over each call, so a handle is
//! live here. Every failure, a caught panic included, is thrown as a `TinyAsrException` with its status.

use std::panic::{AssertUnwindSafe, catch_unwind};

use ::jni::JNIEnv;
use ::jni::objects::{JClass, JFloatArray, JString, JThrowable, JValue};
use ::jni::sys::{jboolean, jfloat, jint, jlong, jstring};

use crate::engine::{
    Engine, Error, LiveSession, MAX_SAMPLES, Result, Status, VAD_SAMPLES, VadStream,
};

/// Runs `f`; a failure or a caught panic is thrown in Java, and `default` returned (Java never sees it).
fn guard<'l, R>(
    env: &mut JNIEnv<'l>,
    default: R,
    f: impl FnOnce(&mut JNIEnv<'l>) -> Result<R>,
) -> R {
    let e = match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(v)) => return v,
        Ok(Err(e)) => e,
        Err(payload) => Error::panicked(&*payload),
    };
    let _ = catch_unwind(AssertUnwindSafe(|| throw(env, &e)));
    default
}

fn throw(env: &mut JNIEnv, e: &Error) {
    // one is already on its way (out of memory, say)
    if env.exception_check().unwrap_or(true) {
        return;
    }
    let thrown = env.new_string(&e.message).and_then(|message| {
        let args = [JValue::Int(e.status as i32), JValue::Object(&message)];
        let exception = env.new_object(
            "com/allternit/tinyasr/TinyAsrException",
            "(ILjava/lang/String;)V",
            &args,
        )?;
        env.throw(JThrowable::from(exception))
    });
    if thrown.is_err() && !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new("java/lang/IllegalStateException", &e.message);
    }
}

/// # Safety: `h` is 0 or a live handle to a `T`.
unsafe fn handle<'a, T>(h: jlong) -> Result<&'a T> {
    unsafe { (h as *const T).as_ref() }.ok_or_else(|| Error::null("the handle"))
}

fn give<T>(value: T) -> jlong {
    Box::into_raw(Box::new(value)) as jlong
}

/// # Safety: `h` is 0 or came from `give::<T>`, and is not used again.
unsafe fn free<T>(h: jlong) {
    if h != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(h as *mut T) })
        }));
    }
}

fn jni_error(what: &str, e: ::jni::errors::Error) -> Error {
    Error::new(Status::Panicked, format!("{what}: {e}"))
}

fn text(env: &mut JNIEnv, s: &JString, what: &str) -> Result<String> {
    if s.is_null() {
        return Err(Error::null(what));
    }
    env.get_string(s)
        .map(String::from)
        .map_err(|e| jni_error(what, e))
}

/// `length` samples of `pcm` from `offset`, copied.
fn samples(env: &JNIEnv, pcm: &JFloatArray, offset: jint, length: jint) -> Result<Vec<f32>> {
    if pcm.is_null() {
        return Err(Error::null("the audio"));
    }
    let have = env
        .get_array_length(pcm)
        .map_err(|e| jni_error("the audio", e))?;
    let bad = || {
        Error::new(
            Status::BadLength,
            format!("{length} samples at {offset} of an array of {have}"),
        )
    };
    let n = usize::try_from(length).map_err(|_| bad())?;
    if offset < 0 || offset.checked_add(length).is_none_or(|end| end > have) || n > MAX_SAMPLES {
        return Err(bad());
    }
    let mut out = vec![0.0; n];
    env.get_float_array_region(pcm, offset, &mut out)
        .map_err(|e| jni_error("the audio", e))?;
    Ok(out)
}

fn java_string(env: &JNIEnv, s: String) -> Result<jstring> {
    env.new_string(s)
        .map(JString::into_raw)
        .map_err(|e| jni_error("the result", e))
}

const NULL: jstring = std::ptr::null_mut();

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_modelsLoad<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    asr_path: JString<'l>,
    vad_path: JString<'l>,
    threads: jint,
) -> jlong {
    guard(&mut env, 0, |env| {
        let (asr, vad) = (
            text(env, &asr_path, "the recognizer path")?,
            text(env, &vad_path, "the VAD path")?,
        );
        Engine::load_files(&asr, &vad, threads.max(0) as u32).map(give)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_modelsFree(
    _: JNIEnv,
    _: JClass,
    models: jlong,
) {
    unsafe { free::<Engine>(models) }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_modelsLanguages<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    models: jlong,
) -> jstring {
    guard(&mut env, NULL, |env| {
        java_string(env, unsafe { handle::<Engine>(models) }?.languages_json())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_transcribe<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    models: jlong,
    lang: JString<'l>,
    beam: jint,
    pcm: JFloatArray<'l>,
    offset: jint,
    length: jint,
) -> jstring {
    guard(&mut env, NULL, |env| {
        let (lang, pcm) = (
            text(env, &lang, "the language")?,
            samples(env, &pcm, offset, length)?,
        );
        let words =
            unsafe { handle::<Engine>(models) }?.transcribe(&lang, beam.max(0) as u32, &pcm)?;
        java_string(env, words)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_sessionNew<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    models: jlong,
    lang: JString<'l>,
    beam: jint,
    low_cpu: jboolean,
) -> jlong {
    guard(&mut env, 0, |env| {
        let lang = text(env, &lang, "the language")?;
        let engine = unsafe { handle::<Engine>(models) }?;
        LiveSession::new(engine, &lang, beam.max(0) as u32, low_cpu != 0).map(give)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_sessionPush<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session: jlong,
    pcm: JFloatArray<'l>,
    offset: jint,
    length: jint,
) -> jstring {
    guard(&mut env, NULL, |env| {
        let pcm = samples(env, &pcm, offset, length)?;
        java_string(env, unsafe { handle::<LiveSession>(session) }?.push(&pcm)?)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_sessionFinish<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session: jlong,
) -> jstring {
    guard(&mut env, NULL, |env| {
        java_string(env, unsafe { handle::<LiveSession>(session) }?.finish()?)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_sessionFree(
    _: JNIEnv,
    _: JClass,
    session: jlong,
) {
    unsafe { free::<LiveSession>(session) }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_vadNew<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    vad_path: JString<'l>,
) -> jlong {
    guard(&mut env, 0, |env| {
        VadStream::load_file(&text(env, &vad_path, "the VAD path")?).map(give)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_vadStep<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    vad: jlong,
    pcm: JFloatArray<'l>,
    offset: jint,
) -> jfloat {
    guard(&mut env, 0.0, |env| {
        let pcm = samples(env, &pcm, offset, VAD_SAMPLES as jint)?;
        unsafe { handle::<VadStream>(vad) }?.step(&pcm)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_vadReset<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    vad: jlong,
) {
    guard(&mut env, (), |_| {
        unsafe { handle::<VadStream>(vad) }?.reset();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_allternit_tinyasr_Native_vadFree(_: JNIEnv, _: JClass, vad: jlong) {
    unsafe { free::<VadStream>(vad) }
}
