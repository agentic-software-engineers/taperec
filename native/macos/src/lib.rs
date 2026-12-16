//! taperec's macOS desktop through Apple's own frameworks: input through `CGEvent`, what is on screen through
//! the Accessibility API and `NSWorkspace`, and the screen recorded through `ScreenCaptureKit`, each behind a safe
//! interface. The unsafe calls into the frameworks
//! stay inside this crate, each with the reason it holds.

pub mod keys;

#[cfg(target_os = "macos")]
pub mod access;
#[cfg(target_os = "macos")]
pub mod capture;
#[cfg(target_os = "macos")]
pub mod input;
