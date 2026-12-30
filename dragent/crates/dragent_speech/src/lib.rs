//! Dictation on the person's own computer.
//!
//! A speech model is downloaded once (`store`), then every dictation runs
//! here: the microphone (`capture`) is recorded by the app and read by a
//! recognizer in a process of its own (`engine`), which the app starts, keeps
//! warm and may kill (`client`). Nothing that was said leaves the computer.

pub mod capture;
pub mod catalog;
mod client;
mod dictate;
#[cfg(feature = "engine")]
mod engine;
#[cfg(any(test, feature = "engine"))]
mod pauses;
pub mod store;
pub mod text;
mod wire;

pub use client::{prepare, set_idle_unload, unload};
pub use dictate::{dictate, kept, listen_to_kept, play, Control, Event, Failure, Kept, Setup, LONGEST_DICTATION};

/// Samples a second, in one channel, everywhere past the microphone.
pub const RATE: usize = 16_000;

/// The app starts its own executable with this to be the recognizer.
pub const SERVICE_ARG: &str = "--dragent-speech-engine";

/// This build has the recognizer in it, and this computer can run it.
pub fn available() -> bool {
    cfg!(feature = "engine") && processor_fits()
}

/// What the recognizer is built to use on Intel and AMD (see
/// `TRANSCRIBE_CMAKE_ARGS` in .cargo/config.toml). Without it the recognizer
/// would crash, so such a computer is offered system speech.
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
fn processor_fits() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("f16c")
        && is_x86_feature_detected!("bmi2")
}

/// Every Mac the app runs on has what its build uses.
#[cfg(not(all(target_arch = "x86_64", not(target_os = "macos"))))]
fn processor_fits() -> bool {
    true
}

/// Be the recognizer when started as one; true when that is done.
pub fn run_if_requested() -> bool {
    if !std::env::args().any(|arg| arg == SERVICE_ARG) {
        return false;
    }
    #[cfg(feature = "engine")]
    engine::serve();
    true
}
