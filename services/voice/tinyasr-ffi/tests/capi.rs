//! The C API as a host sees it. The last test needs real files and is skipped without them:
//! TINYASR_TEST_PACK (an unpacked .tzf with English), TINYASR_TEST_VAD (TinyASR's silero_vad.onnx) and
//! TINYASR_TEST_CLIP (English speech, WAV, 16 kHz mono 16-bit).

use std::ffi::{CStr, CString, c_char};
use std::ptr::{null, null_mut};

use tinyasr_ffi::capi::*;
use tinyasr_ffi::engine::{Engine, MAX_SAMPLES, Status, VAD_SAMPLES};

const NULL: i32 = Status::NullPointer as i32;
const LENGTH: i32 = Status::BadLength as i32;
const ARGUMENT: i32 = Status::BadArgument as i32;
const LOAD: i32 = Status::LoadFailed as i32;
const LANGUAGE: i32 = Status::BadLanguage as i32;
const FINISHED: i32 = Status::Finished as i32;

fn take(s: *mut c_char) -> String {
    assert!(!s.is_null());
    let text = unsafe { CStr::from_ptr(s) }.to_str().unwrap().to_owned();
    unsafe { tasr_string_free(s) };
    text
}

#[test]
fn null_is_an_error_or_does_nothing() {
    unsafe {
        let (mut models, mut session, mut vad, mut text, mut prob) =
            (null_mut(), null_mut(), null_mut(), null_mut(), 1.0);
        let junk = [0u8; 64];
        assert_eq!(
            tasr_models_load(null(), 64, junk.as_ptr(), 64, 1, &mut models, null_mut(), 0),
            NULL
        );
        assert_eq!(
            tasr_models_load(
                junk.as_ptr(),
                64,
                junk.as_ptr(),
                64,
                1,
                null_mut(),
                null_mut(),
                0
            ),
            NULL
        );
        assert_eq!(
            tasr_models_load_files(null(), null(), 1, &mut models, null_mut(), 0),
            NULL
        );
        assert_eq!(tasr_models_languages(null(), &mut text), NULL);
        assert_eq!(
            tasr_session_new(null(), c"en".as_ptr(), 0, 0, &mut session, null_mut(), 0),
            NULL
        );
        assert_eq!(tasr_session_push(null(), null(), 0, &mut text), NULL);
        assert_eq!(tasr_session_finish(null(), &mut text), NULL);
        assert_eq!(
            tasr_transcribe(
                null(),
                c"en".as_ptr(),
                0,
                null(),
                0,
                &mut text,
                null_mut(),
                0
            ),
            NULL
        );
        assert_eq!(tasr_vad_new(null(), 0, &mut vad, null_mut(), 0), NULL);
        assert_eq!(tasr_vad_step(null(), null(), VAD_SAMPLES, &mut prob), NULL);
        assert_eq!(tasr_vad_reset(null()), NULL);
        assert!(models.is_null() && session.is_null() && vad.is_null() && text.is_null());
        assert_eq!(prob, 0.0);
        tasr_models_free(null_mut());
        tasr_session_free(null_mut());
        tasr_vad_free(null_mut());
        tasr_string_free(null_mut());
    }
}

#[test]
fn bad_model_files_say_why() {
    unsafe {
        let junk = [7u8; 64];
        let mut models = null_mut();
        let mut err = [1 as c_char; 8];
        let load = |len: usize, models: &mut *mut Engine, err: &mut [c_char]| {
            tasr_models_load(
                junk.as_ptr(),
                len,
                junk.as_ptr(),
                64,
                1,
                models,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(load(0, &mut models, &mut err), LENGTH);
        assert_eq!(load(64, &mut models, &mut err), LOAD);
        assert!(models.is_null());
        // cut to fit, and still a string
        let why = CStr::from_ptr(err.as_ptr()).to_str().unwrap();
        assert!(!why.is_empty() && why.len() < err.len());
        let missing = c"/nonexistent/pack.tzf".as_ptr();
        assert_eq!(
            tasr_models_load_files(missing, missing, 1, &mut models, null_mut(), 0),
            LOAD
        );
        let bad_utf8 = [0xffu8, 0];
        assert_eq!(
            tasr_models_load_files(
                bad_utf8.as_ptr().cast(),
                missing,
                1,
                &mut models,
                null_mut(),
                0
            ),
            ARGUMENT
        );
        let mut vad = null_mut();
        assert_eq!(
            tasr_vad_new(junk.as_ptr(), 64, &mut vad, null_mut(), 0),
            LOAD
        );
        assert!(vad.is_null());
    }
}

#[test]
fn every_status_has_a_message() {
    for status in -1..9 {
        assert!(
            !unsafe { CStr::from_ptr(tasr_status_message(status)) }
                .to_bytes()
                .is_empty()
        );
    }
    assert_eq!(tasr_abi_version(), 1);
}

#[test]
fn recognizes_speech_after_the_models_are_freed() {
    let var = |name: &str| std::env::var(name).ok().and_then(|v| CString::new(v).ok());
    let (Some(pack), Some(vad_path), Some(clip)) = (
        var("TINYASR_TEST_PACK"),
        var("TINYASR_TEST_VAD"),
        std::env::var_os("TINYASR_TEST_CLIP"),
    ) else {
        eprintln!(
            "skipped: TINYASR_TEST_PACK, TINYASR_TEST_VAD and TINYASR_TEST_CLIP are not all set"
        );
        return;
    };
    let wav = std::fs::read(clip).unwrap();
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm: Vec<f32> = wav[data..]
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect();
    unsafe {
        let (mut models, mut session, mut text) = (null_mut(), null_mut(), null_mut());
        assert_eq!(
            tasr_models_load_files(
                pack.as_ptr(),
                vad_path.as_ptr(),
                2,
                &mut models,
                null_mut(),
                0
            ),
            0
        );
        assert_eq!(tasr_models_languages(models, &mut text), 0);
        assert!(take(text).contains("\"en\""));
        assert_eq!(
            tasr_transcribe(
                models,
                c"en".as_ptr(),
                0,
                pcm.as_ptr(),
                pcm.len(),
                &mut text,
                null_mut(),
                0
            ),
            0
        );
        assert!(take(text).contains("\"text\""));
        assert_eq!(
            tasr_session_new(models, c"en,es".as_ptr(), 0, 0, &mut session, null_mut(), 0),
            LANGUAGE
        );
        assert_eq!(
            tasr_session_new(models, c"en".as_ptr(), 17, 0, &mut session, null_mut(), 0),
            ARGUMENT
        );
        assert!(session.is_null());
        assert_eq!(
            tasr_session_new(models, c"en".as_ptr(), 0, 0, &mut session, null_mut(), 0),
            0
        );
        tasr_models_free(models); // the session has its own share

        assert_eq!(tasr_session_push(session, null(), 0, &mut text), 0);
        assert_eq!(take(text), "[]");
        assert_eq!(tasr_session_push(session, null(), 16, &mut text), NULL);
        assert_eq!(
            tasr_session_push(session, pcm.as_ptr(), MAX_SAMPLES + 1, &mut text),
            LENGTH
        );
        assert_eq!(
            tasr_session_push(session, [f32::NAN].as_ptr(), 1, &mut text),
            ARGUMENT
        );
        let mut events = String::new();
        for chunk in pcm.chunks(1600) {
            assert_eq!(
                tasr_session_push(session, chunk.as_ptr(), chunk.len(), &mut text),
                0
            );
            events += &take(text);
        }
        assert_eq!(tasr_session_finish(session, &mut text), 0);
        events += &take(text);
        assert!(
            events.contains("\"partial\"") && events.contains("\"commit\""),
            "{events}"
        );
        assert_eq!(tasr_session_finish(session, &mut text), FINISHED);
        assert_eq!(
            tasr_session_push(session, pcm.as_ptr(), 1, &mut text),
            FINISHED
        );
        assert!(text.is_null());
        tasr_session_free(session);

        let (mut vad, mut prob, mut top) = (null_mut(), 0.0f32, 0.0f32);
        assert_eq!(
            tasr_vad_new_file(vad_path.as_ptr(), &mut vad, null_mut(), 0),
            0
        );
        assert_eq!(
            tasr_vad_step(vad, pcm.as_ptr(), VAD_SAMPLES - 1, &mut prob),
            LENGTH
        );
        for chunk in pcm.chunks_exact(VAD_SAMPLES) {
            assert_eq!(
                tasr_vad_step(vad, chunk.as_ptr(), chunk.len(), &mut prob),
                0
            );
            top = top.max(prob);
        }
        assert!(top > 0.5, "no speech heard: {top}");
        assert_eq!(tasr_vad_reset(vad), 0);
        tasr_vad_free(vad);
    }
}
