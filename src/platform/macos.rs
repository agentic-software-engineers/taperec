//! macOS: the desktop through Apple's own frameworks in `taperec-macos`, and the screen captured by
//! `ScreenCaptureKit` in the `taperec-desktop` helper, or by ffmpeg.

use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, SystemTime};

#[cfg(target_os = "macos")]
mod desktop;

#[cfg(target_os = "macos")]
use super::RecorderChoice;
#[cfg(any(target_os = "macos", test))]
use super::Shortcut;
use super::{CaptureError, Error, Recorder};
#[cfg(target_os = "macos")]
use crate::process::SystemRunner;
use crate::process::{Output, Runner};
use crate::recorder::{self, Recording};
#[cfg(any(target_os = "macos", test))]
use crate::tape::{Key, Modifier};

#[cfg(target_os = "macos")]
pub use desktop::MacDesktop;

/// The Swift helper that captures the screen and names the H.264 encoder (`tools/desktop`).
const HELPER: &str = "taperec-desktop";
/// What the helper prints once the first frame is written.
const RECORDING: &str = "recording";
/// How long screen capture may take to start.
const RECORDING_LIMIT: Duration = Duration::from_secs(30);
/// How long the encoder query may take.
const QUERY_LIMIT: Duration = Duration::from_secs(10);

/// The capture helper, run through a [`Runner`].
pub struct Helper<R: Runner> {
    runner: R,
}

impl<R: Runner> Helper<R> {
    /// The helper run through `runner`.
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    /// Whether this Mac encodes H.264 in hardware, which makes `ScreenCaptureKit` capture the cheaper one.
    ///
    /// # Errors
    ///
    /// Fails if the helper fails to answer.
    pub fn hardware_encoder(&mut self) -> Result<bool, Error> {
        let output = self.helper(&["encoder"], QUERY_LIMIT)?.stdout;
        // Read the helper's word for the encoder
        match output.trim() {
            "hardware" => Ok(true),
            "software" => Ok(false),
            _ => Err(Error::UnexpectedOutput {
                what: "the H.264 encoder",
                output,
            }),
        }
    }

    fn helper(&mut self, args: &[&str], limit: Duration) -> Result<Output, Error> {
        self.runner.run(HELPER, args, limit)
    }
}

/// The macOS desktop taperec plays tapes on.
#[cfg(target_os = "macos")]
pub type Native = MacDesktop<SystemRunner>;

/// The macOS screen recorder.
#[cfg(target_os = "macos")]
pub type NativeRecorder = ScreenRecorder;

/// The macOS desktop and the recorder `choice` names. `Auto` picks `ScreenCaptureKit` where the Mac encodes
/// H.264 in hardware, as software encoding in `VideoToolbox` costs about three times libx264's CPU.
///
/// # Errors
///
/// [`Error::Untrusted`] while the process lacks Accessibility access, or a failed encoder query.
#[cfg(target_os = "macos")]
pub fn native(choice: RecorderChoice) -> Result<(Native, NativeRecorder), Error> {
    let desktop = MacDesktop::new(SystemRunner::default())?;
    // Follow the user's choice, and ask the Mac for its encoder on `Auto`
    let screencapturekit = match choice {
        RecorderChoice::Ffmpeg => false,
        RecorderChoice::ScreenCaptureKit => true,
        RecorderChoice::Auto => Helper::new(SystemRunner::default()).hardware_encoder()?,
    };
    let capture = if screencapturekit {
        Capture::ScreenCaptureKit
    } else {
        // Capture with ffmpeg otherwise
        Capture::Ffmpeg
    };
    Ok((desktop, ScreenRecorder::new(capture)))
}

/// How the screen is captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// ffmpeg's avfoundation input encoded with libx264: cheapest when encoding runs in software.
    Ffmpeg,
    /// `ScreenCaptureKit` encoded by `VideoToolbox` in the helper: cheapest with a hardware encoder.
    ScreenCaptureKit,
}

/// The screen captured by `capture`, its frames stamped with wall-clock time.
pub struct ScreenRecorder {
    capture: Capture,
    recording: Option<Recording>,
}

impl ScreenRecorder {
    /// A recorder that captures with `capture` once started.
    #[must_use]
    pub fn new(capture: Capture) -> Self {
        Self {
            capture,
            recording: None,
        }
    }
}

impl Recorder for ScreenRecorder {
    fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
        // Start the capture and wait for its sign that frames are being written
        let recording = match self.capture {
            Capture::Ffmpeg => {
                let args = recorder::ffmpeg_args(recorder::FPS, out);
                let mut recording = Recording::start("ffmpeg", &args)?;
                // Wait for the file's header, which ffmpeg writes once its first frame is encoded
                recording.wait_for_file(out, RECORDING_LIMIT)?;
                recording
            }
            Capture::ScreenCaptureKit => {
                let mut recording = Recording::start(HELPER, &record_args(out))?;
                recording.wait_for(RECORDING, RECORDING_LIMIT)?;
                recording
            }
        };
        self.recording = Some(recording);
        Ok(())
    }

    fn raw_extension(&self) -> &'static str {
        // Name the container each capture writes
        match self.capture {
            // Write live Matroska, which keeps wall-clock times and survives a kill
            Capture::Ffmpeg => "mkv",
            Capture::ScreenCaptureKit => "mov",
        }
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

    /// Seconds since the Unix epoch, the clock both captures stamp frames with.
    fn clock(&self) -> Duration {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
    }
}

/// Helper arguments that record the screen into `out`.
fn record_args(out: &Path) -> [OsString; 2] {
    [OsString::from("record"), out.as_os_str().to_owned()]
}

/// The keycaps macOS shows for `shortcut`: modifiers in the menus' order ⌃ ⌥ ⇧ ⌘, then the key.
#[cfg(any(target_os = "macos", test))]
fn shortcut_labels(shortcut: Shortcut<'_>) -> Vec<String> {
    // Show ⌘V for a paste, the chord the helper pastes with
    let Shortcut::Chord(chord) = shortcut else {
        return vec!["⌘".to_owned(), "V".to_owned()];
    };
    let held = |wanted: &[Modifier]| chord.modifiers().iter().any(|m| wanted.contains(m));
    let modifiers = [
        (&[Modifier::Fn][..], "fn"),
        (&[Modifier::Ctrl], "⌃"),
        (&[Modifier::Alt], "⌥"),
        (&[Modifier::Shift], "⇧"),
        (&[Modifier::Primary, Modifier::Cmd], "⌘"),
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
    use std::time::Duration;

    use super::*;
    use crate::fixture::{OUTPUT, RAW_CAPTURE};
    use crate::process::command_line;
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

    /// Replies to each call from a script of canned outputs.
    #[derive(Default)]
    struct Fake {
        replies: Vec<(&'static str, String)>,
        clock: Duration,
    }

    impl Fake {
        /// Queues `stdout` for the next call that starts with `prefix`.
        fn reply(mut self, prefix: &'static str, stdout: &str) -> Self {
            self.replies.push((prefix, stdout.into()));
            self
        }
    }

    impl Runner for Fake {
        fn run(&mut self, program: &str, args: &[&str], _: Duration) -> Result<Output, Error> {
            let line = command_line(program, args);
            let stdout = self
                .replies
                .iter()
                .position(|(prefix, _)| line.starts_with(prefix))
                .map(|i| self.replies.remove(i).1)
                .unwrap_or_default();
            Ok(Output {
                stdout,
                stderr: String::new(),
            })
        }

        fn sleep(&mut self, duration: Duration) {
            self.clock += duration;
        }

        fn elapsed(&mut self) -> Duration {
            self.clock
        }
    }
    // Shortcuts read as the symbols and names of a Mac keyboard.
    #[test]
    fn shortcuts_read_as_on_a_mac_keyboard() {
        assert_eq!(labels("primary+shift+p"), ["⇧", "⌘", "P"]);
        assert_eq!(labels("cmd+alt+ctrl+x"), ["⌃", "⌥", "⌘", "X"]);
        assert_eq!(labels("primary+cmd+k"), ["⌘", "K"]);
        assert_eq!(labels("return"), ["⏎"]);
        assert_eq!(labels("shift+arrow-up"), ["⇧", "↑"]);
        assert_eq!(labels("page-up"), ["⇞"]);
        assert_eq!(labels("enter"), ["Enter"]);
        assert_eq!(labels("fn+f5"), ["fn", "F5"]);
        assert_eq!(labels("num-plus"), ["Num Plus"]);
        assert_eq!(labels("space"), ["Space"]);
        assert_eq!(shortcut_labels(Shortcut::Paste), ["⌘", "V"]);
    }

    // The helper reports whether the encoder is hardware and rejects any other answer.
    #[test]
    fn reports_whether_the_encoder_is_hardware() {
        let mut helper =
            Helper::new(Fake::default().reply("taperec-desktop encoder", "hardware\n"));
        assert_eq!(helper.hardware_encoder(), Ok(true));
        let mut helper =
            Helper::new(Fake::default().reply("taperec-desktop encoder", "software\n"));
        assert_eq!(helper.hardware_encoder(), Ok(false));
        let mut helper = Helper::new(Fake::default().reply("taperec-desktop encoder", "maybe\n"));
        assert!(matches!(
            helper.hardware_encoder(),
            Err(Error::UnexpectedOutput { .. })
        ));
    }

    // An ffmpeg capture writes Matroska and a ScreenCaptureKit capture writes a QuickTime movie.
    #[test]
    fn ffmpeg_captures_matroska_and_the_helper_movies() {
        assert_eq!(ScreenRecorder::new(Capture::Ffmpeg).raw_extension(), "mkv");
        assert_eq!(
            ScreenRecorder::new(Capture::ScreenCaptureKit).raw_extension(),
            "mov"
        );
    }

    // A ScreenCaptureKit capture records through the helper.
    #[test]
    fn records_through_the_helper() {
        assert_eq!(
            record_args(Path::new(RAW_CAPTURE)),
            [OsString::from("record"), OsString::from(RAW_CAPTURE)]
        );
    }
}
