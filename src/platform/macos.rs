//! macOS: the desktop and the screen capture through Apple's own frameworks in `taperec-macos`, or the screen
//! captured by ffmpeg.

use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::{Duration, SystemTime};

#[cfg(target_os = "macos")]
mod desktop;

#[cfg(target_os = "macos")]
use super::Error;
#[cfg(target_os = "macos")]
use super::RecorderChoice;
#[cfg(any(target_os = "macos", test))]
use super::Shortcut;
use super::{CaptureError, Recorder};
#[cfg(target_os = "macos")]
use crate::process::SystemRunner;
use crate::recorder::{self, Recording};
#[cfg(any(target_os = "macos", test))]
use crate::tape::{Key, Modifier};

#[cfg(target_os = "macos")]
pub use desktop::MacDesktop;

/// How long screen capture may take to start.
const RECORDING_LIMIT: Duration = Duration::from_secs(30);

/// The macOS desktop taperec plays tapes on.
#[cfg(target_os = "macos")]
pub type Native = MacDesktop<SystemRunner>;

/// The macOS screen recorder.
#[cfg(target_os = "macos")]
pub type NativeRecorder = MacRecorder;

/// The desktop of this Mac.
///
/// # Errors
///
/// [`Error::Untrusted`] while the process lacks Accessibility access.
#[cfg(target_os = "macos")]
pub fn desktop() -> Result<Native, Error> {
    MacDesktop::new(SystemRunner::default())
}

/// The recorder `choice` names. `Auto` picks the native capture where the Mac encodes H.264 in hardware, as
/// software encoding in `VideoToolbox` costs about three times libx264's CPU, and ffmpeg elsewhere.
///
/// # Errors
///
/// None so far: every choice has a recorder on macOS.
#[cfg(target_os = "macos")]
pub fn recorder(choice: RecorderChoice) -> Result<NativeRecorder, Error> {
    // Follow the user's choice, and ask the Mac for its encoder on `Auto`
    let native = match choice {
        RecorderChoice::Native => true,
        RecorderChoice::Ffmpeg => false,
        RecorderChoice::Auto => taperec_macos::capture::hardware_encoder(),
    };
    // Capture within the process when the native recorder is chosen
    Ok(if native {
        MacRecorder::Native(SessionRecorder::default())
    } else {
        // Capture with ffmpeg otherwise
        MacRecorder::Ffmpeg(FfmpegRecorder::default())
    })
}

/// The macOS recorder chosen for a run.
#[cfg(target_os = "macos")]
pub enum MacRecorder {
    /// The screen captured within the process.
    Native(SessionRecorder),
    /// The screen captured by an ffmpeg process.
    Ffmpeg(FfmpegRecorder),
}

#[cfg(target_os = "macos")]
impl MacRecorder {
    fn chosen(&mut self) -> &mut dyn Recorder {
        // Hand over the recorder that runs
        match self {
            Self::Native(recorder) => recorder,
            Self::Ffmpeg(recorder) => recorder,
        }
    }
}

#[cfg(target_os = "macos")]
impl Recorder for MacRecorder {
    fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
        self.chosen().start(out)
    }

    fn check(&mut self) -> Result<(), CaptureError> {
        self.chosen().check()
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.chosen().stop()
    }

    fn abort(&mut self) {
        self.chosen().abort();
    }

    fn clock(&self) -> Duration {
        wall_clock()
    }

    fn raw_extension(&self) -> &'static str {
        // Name the container the chosen recorder writes
        match self {
            Self::Native(recorder) => recorder.raw_extension(),
            Self::Ffmpeg(recorder) => recorder.raw_extension(),
        }
    }
}

/// The screen captured within the process by `ScreenCaptureKit` and encoded by `VideoToolbox` into a
/// `QuickTime` movie.
#[cfg(target_os = "macos")]
#[derive(Default)]
pub struct SessionRecorder {
    session: Option<taperec_macos::capture::Session>,
}

#[cfg(target_os = "macos")]
impl Recorder for SessionRecorder {
    fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
        let session = taperec_macos::capture::start(out, RECORDING_LIMIT).map_err(captured)?;
        self.session = Some(session);
        Ok(())
    }

    fn check(&mut self) -> Result<(), CaptureError> {
        self.session
            .as_ref()
            .map_or(Ok(()), |s| s.check().map_err(captured))
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.session
            .take()
            .map_or(Ok(()), |s| s.finish().map_err(captured))
    }

    fn abort(&mut self) {
        // Abort a recording in progress
        if let Some(session) = self.session.take() {
            session.abort();
        }
    }

    fn clock(&self) -> Duration {
        wall_clock()
    }

    fn raw_extension(&self) -> &'static str {
        "mov"
    }
}

/// A failure of the in-process capture, as the recorder reports it.
#[cfg(target_os = "macos")]
fn captured(error: taperec_macos::capture::CaptureError) -> CaptureError {
    CaptureError::Capture(error.0)
}

/// The main display as ffmpeg's avfoundation input lists it.
const SCREEN: &str = "Capture screen 0";

/// ffmpeg's avfoundation input for the main display, with the cursor and clicks, at `fps`.
fn screen_input(fps: NonZeroU32) -> Vec<OsString> {
    let fps = fps.to_string();
    #[rustfmt::skip]
    let input = [
        "-f", "avfoundation", "-capture_cursor", "1", "-capture_mouse_clicks", "1",
        "-pixel_format", "bgr0", "-framerate", &fps, "-i", SCREEN,
    ];
    input.into_iter().map(OsString::from).collect()
}

/// The screen captured by ffmpeg's avfoundation input, encoded with libx264 into live Matroska, which keeps
/// wall-clock times and survives a kill.
#[derive(Default)]
pub struct FfmpegRecorder {
    recording: Option<Recording>,
}

impl Recorder for FfmpegRecorder {
    fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
        let args = recorder::ffmpeg_args(&screen_input(recorder::FPS), out);
        let mut recording = Recording::start("ffmpeg", &args)?;
        // Wait for the file's header, which ffmpeg writes once its first frame is encoded
        recording.wait_for_file(out, RECORDING_LIMIT)?;
        self.recording = Some(recording);
        Ok(())
    }

    fn check(&mut self) -> Result<(), CaptureError> {
        self.recording.as_mut().map_or(Ok(()), Recording::check)
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.recording.take().map_or(Ok(()), Recording::stop)
    }

    fn abort(&mut self) {
        // Abort a recording in progress
        if let Some(recording) = self.recording.take() {
            recording.abort();
        }
    }

    fn clock(&self) -> Duration {
        wall_clock()
    }

    fn raw_extension(&self) -> &'static str {
        "mkv"
    }
}

/// Seconds since the Unix epoch, the clock every capture stamps its frames with.
fn wall_clock() -> Duration {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
}

/// The keycaps macOS shows for `shortcut`: modifiers in the menus' order ⌃ ⌥ ⇧ ⌘, then the key.
#[cfg(any(target_os = "macos", test))]
fn shortcut_labels(shortcut: Shortcut<'_>) -> Vec<String> {
    // Show ⌘V for a paste, the chord a paste presses
    let Shortcut::Chord(chord) = shortcut else {
        return vec!["⌘".to_owned(), "V".to_owned()];
    };
    let held = |wanted: &[Modifier]| chord.modifiers().iter().any(|m| wanted.contains(m));
    let modifiers = [
        (&[Modifier::Ctrl][..], "⌃"),
        (&[Modifier::Alt], "⌥"),
        (&[Modifier::Shift], "⇧"),
        (&[Modifier::Primary, Modifier::Meta], "⌘"),
    ];
    let mut labels: Vec<String> = modifiers
        .iter()
        .filter(|(wanted, _)| held(wanted))
        .map(|(_, label)| (*label).to_owned())
        .collect();
    // Add the key after the modifiers, as a capital letter or its symbol
    labels.push(match chord.key() {
        Key::Char(c) => c.to_ascii_uppercase().to_string(),
        Key::Named(name) => key_label(name),
    });
    labels
}

/// A named key as its symbol on a Mac keyboard, or its name in words where Inter lacks the symbol, e.g. `Page Up`.
#[cfg(any(target_os = "macos", test))]
fn key_label(name: &str) -> String {
    // Take the Mac symbol, and spell out the other keys in title case
    let symbol = match name {
        "return" => "⏎",
        "esc" => "⎋",
        "tab" => "⇥",
        "delete" => "⌫",
        "fwd-delete" => "⌦",
        "arrow-up" => "↑",
        "arrow-down" => "↓",
        "arrow-left" => "←",
        "arrow-right" => "→",
        "page-up" => "⇞",
        "page-down" => "⇟",
        "home" => "↖",
        "end" => "↘",
        _ => {
            return name
                .split('-')
                .map(|word| {
                    let mut chars = word.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_ascii_uppercase().to_string() + chars.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
    };
    symbol.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::OUTPUT;
    use crate::tape::{self, Step};

    /// The keyboard labels of the chord a one-key tape presses.
    fn labels(chord: &str) -> Vec<String> {
        let tape = tape::parse(&format!(
            "version: 1\noutput: {OUTPUT}\nsteps:\n  - key: {chord}\n"
        ))
        .unwrap();
        // Read the labels of the key step and fail on any other step
        match &tape.steps[0] {
            Step::Key(chord) => shortcut_labels(Shortcut::Chord(chord)),
            other => panic!("{other:?}"),
        }
    }

    // Chords read as the symbols and names of a Mac keyboard.
    #[test]
    fn chords_read_as_on_a_mac_keyboard() {
        let cases: [(&str, &[&str]); 10] = [
            ("primary+shift+p", &["⇧", "⌘", "P"]),
            ("meta+alt+ctrl+x", &["⌃", "⌥", "⌘", "X"]),
            ("primary+meta+k", &["⌘", "K"]),
            ("return", &["⏎"]),
            ("shift+arrow-up", &["⇧", "↑"]),
            ("page-up", &["⇞"]),
            ("enter", &["Enter"]),
            ("f5", &["F5"]),
            ("num-plus", &["Num Plus"]),
            ("space", &["Space"]),
        ];

        // Compare each chord's labels with the keycaps a Mac keyboard shows
        for (chord, keycaps) in cases {
            assert_eq!(labels(chord), keycaps, "{chord}");
        }
    }

    // A paste reads as the Command V a Mac presses for it.
    #[test]
    fn a_paste_reads_as_command_v() {
        let read = shortcut_labels(Shortcut::Paste);

        assert_eq!(read, ["⌘", "V"]);
    }

    // Every key a tape names has its key on a Mac keyboard.
    #[test]
    fn every_named_key_has_its_mac_key() {
        // Look up each name the tape language knows
        for name in crate::tape::NAMED_KEYS {
            assert!(taperec_macos::keys::named(name).is_some(), "{name}");
        }
    }

    // An ffmpeg capture writes live Matroska, which keeps wall-clock times and survives a kill.
    #[test]
    fn ffmpeg_captures_matroska() {
        let extension = FfmpegRecorder::default().raw_extension();

        assert_eq!(extension, "mkv");
    }

    // ffmpeg reads the main display through avfoundation, with the cursor and clicks, at the frame rate.
    #[test]
    fn ffmpeg_reads_the_main_display_with_cursor_and_clicks() {
        let input: Vec<String> = screen_input(NonZeroU32::new(30).unwrap())
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-f", "avfoundation", "-capture_cursor", "1", "-capture_mouse_clicks", "1",
            "-pixel_format", "bgr0", "-framerate", "30", "-i", "Capture screen 0",
        ];
        assert_eq!(input, expected);
    }
}
