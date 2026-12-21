//! The desktop and recorder on an OS taperec has no implementation for yet. Both types have no values, so
//! [`desktop`] and [`recorder`] report the OS by name, and every capability the traits add is matched here as
//! well.

use std::path::Path;
use std::time::Duration;

use super::{CaptureError, Control, Error, Platform, Recorder, RecorderChoice, Shortcut, Window};
use crate::tape::{AppName, KeyChord, Point, ShellCommand};

/// A desktop on an OS without an implementation, which never exists.
#[derive(Debug)]
pub enum Native {}

/// A recorder on an OS without an implementation, which never exists.
#[derive(Debug)]
pub enum NativeRecorder {}

/// The desktop of the OS taperec runs on, named as the error that it has no implementation yet.
///
/// # Errors
///
/// [`Error::UnsupportedOs`] always.
pub fn desktop() -> Result<Native, Error> {
    Err(Error::UnsupportedOs(std::env::consts::OS))
}

/// The recorder of the OS taperec runs on, named as the error that it has no implementation yet.
///
/// # Errors
///
/// [`Error::UnsupportedOs`] always.
pub fn recorder(_choice: RecorderChoice) -> Result<NativeRecorder, Error> {
    Err(Error::UnsupportedOs(std::env::consts::OS))
}

impl Platform for Native {
    fn sleep(&mut self, _: Duration) {
        match *self {}
    }

    fn elapsed(&mut self) -> Duration {
        match *self {}
    }

    fn pointer(&mut self) -> Result<Point, Error> {
        match *self {}
    }

    fn move_to(&mut self, _: Point) -> Result<(), Error> {
        match *self {}
    }

    fn click(&mut self) -> Result<(), Error> {
        match *self {}
    }

    fn key(&mut self, _: &KeyChord) -> Result<(), Error> {
        match *self {}
    }

    fn shortcut_labels(&self, _: Shortcut<'_>) -> Vec<String> {
        match *self {}
    }

    fn type_text(&mut self, _: &str, _: Duration) -> Result<(), Error> {
        match *self {}
    }

    fn paste(&mut self, _: &str) -> Result<(), Error> {
        match *self {}
    }

    fn window_at(&mut self, _: Point) -> Result<Option<Window>, Error> {
        match *self {}
    }

    fn windows(&mut self, _: Duration) -> Result<Vec<String>, Error> {
        match *self {}
    }

    fn buttons(&mut self, _: Duration) -> Result<Vec<Control>, Error> {
        match *self {}
    }

    fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
        match *self {}
    }

    fn focus(&mut self, _: &AppName, _: Duration) -> Result<bool, Error> {
        match *self {}
    }

    fn shell(&mut self, _: &ShellCommand, _: Duration) -> Result<bool, Error> {
        match *self {}
    }

    fn screenshot(&mut self, _: &Path) -> Result<(), Error> {
        match *self {}
    }
}

impl Recorder for NativeRecorder {
    fn start(&mut self, _: &Path) -> Result<(), CaptureError> {
        match *self {}
    }

    fn check(&mut self) -> Result<(), CaptureError> {
        match *self {}
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        match *self {}
    }

    fn abort(&mut self) {
        match *self {}
    }

    fn clock(&self) -> Duration {
        match *self {}
    }

    fn raw_extension(&self) -> &'static str {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Asking for the desktop on an OS still awaiting its implementation names the OS, so the user learns where
    // taperec records.
    #[test]
    fn asking_for_the_desktop_names_the_os() {
        let os = Error::UnsupportedOs(std::env::consts::OS);

        let desktop = desktop().err();

        assert_eq!(desktop, Some(os));
    }

    // Asking for the recorder on an OS still awaiting its implementation names the OS, so the user learns where
    // taperec records.
    #[test]
    fn asking_for_the_recorder_names_the_os() {
        let os = Error::UnsupportedOs(std::env::consts::OS);

        let recorder = recorder(RecorderChoice::Auto).err();

        assert_eq!(recorder, Some(os));
    }
}
