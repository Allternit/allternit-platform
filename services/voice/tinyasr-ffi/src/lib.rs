//! TinyASR for apps: one safe core ([`engine`]) behind three sets of exports.
//!
//! - C API ([`capi`], `include/tinyasr_ffi.h`): iOS, and the browser build, which exports the same functions.
//! - JNI (`jni`, feature `jni`): the native half of the Java classes in `android/java`.
//!
//! Why this sits on the Rust API and not on tinyasr's own C API (`include/tinyasr.h`): there a session borrows the
//! models for `'static`, so freeing them in the wrong order is a use after free, and a panic inside an `extern "C"`
//! function ends the app. Here a session owns a share of its models, and every export catches panics.
//!
//! On wasm a panic cannot be caught: it traps, and the page must drop that instance (`web/tinyasr.mjs` does).

// .cargo/config.toml builds release with panic = "abort", which would turn every caught panic into a crash.
#[cfg(all(feature = "dist", panic = "abort", not(target_arch = "wasm32")))]
compile_error!(
    "build the tinyasr-ffi artifacts with panic = \"unwind\": use scripts/build-tinyasr-artifacts.sh"
);

pub mod capi;
pub mod engine;
#[cfg(feature = "jni")]
pub mod jni;
