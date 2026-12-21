//! What a desktop must offer to play tapes, and how it fails. Each OS has one implementation, chosen in one
//! place: [`desktop`] and [`recorder`] give the desktop and recorder of the OS taperec runs on.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::tape::{AppName, KeyChord, Point, Rect, ShellCommand};

#[cfg(any(test, feature = "contract"))]
pub mod contract;
#[cfg(not(target_os = "macos"))]
mod elsewhere;
#[cfg(test)]
pub(crate) mod fake;
pub mod macos;

#[cfg(not(target_os = "macos"))]
pub use elsewhere::{desktop, recorder, Native, NativeRecorder};
#[cfg(target_os = "macos")]
pub use macos::{desktop, recorder, Native, NativeRecorder};

/// Which recorder captures the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecorderChoice {
    /// The OS's own capture where it encodes H.264 in hardware, ffmpeg elsewhere.
    #[default]
    Auto,
    /// The OS's own capture and encoder: `ScreenCaptureKit` with `VideoToolbox` on macOS.
    Native,
    /// ffmpeg's screen input with libx264, on every OS that records.
    Ffmpeg,
}

/// A shortcut shown as keycaps: a pressed chord, or the keystroke a paste sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut<'a> {
    /// A `key` step's chord.
    Chord(&'a KeyChord),
    /// A `paste` step's keystroke.
    Paste,
}

/// What a desktop must offer to play tapes: input, what is on screen, a shell and a clock.
///
/// Queries take a `limit` bounding one attempt, so the waits built on them keep their deadlines.
pub trait Platform {
    /// Waits for `duration`.
    fn sleep(&mut self, duration: Duration);

    /// Monotonic time since the platform was created.
    fn elapsed(&mut self) -> Duration;

    /// Where the pointer is.
    ///
    /// # Errors
    ///
    /// Fails if the platform withholds the position.
    fn pointer(&mut self) -> Result<Point, Error>;

    /// Moves the pointer to `point`.
    ///
    /// # Errors
    ///
    /// Fails if the platform rejects the move.
    fn move_to(&mut self, point: Point) -> Result<(), Error>;

    /// Left-clicks where the pointer is.
    ///
    /// # Errors
    ///
    /// Fails if the platform rejects the click.
    fn click(&mut self) -> Result<(), Error>;

    /// Presses a chord, holding its modifiers. `primary` means the platform's main shortcut modifier.
    ///
    /// # Errors
    ///
    /// Fails if the platform rejects the keys.
    fn key(&mut self, chord: &KeyChord) -> Result<(), Error>;

    /// How this platform labels `shortcut`, one keycap each, e.g. `["⌘", "V"]` for a paste on macOS.
    fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String>;

    /// Types `text`, keystroke `i` starting `i` times `delay` after the first, `\n` and `\t` as Return and Tab.
    ///
    /// # Errors
    ///
    /// [`Error::Untypable`] when a character lies outside the keyboard layout, before anything is typed.
    fn type_text(&mut self, text: &str, delay: Duration) -> Result<(), Error>;

    /// Puts `text` on the clipboard and pastes it with one keystroke.
    ///
    /// # Errors
    ///
    /// Fails if the clipboard or the keystroke fails.
    fn paste(&mut self, text: &str) -> Result<(), Error>;

    /// The topmost window at `at` and the app it belongs to, if a window is there.
    ///
    /// # Errors
    ///
    /// A failed query, or an unreadable answer.
    fn window_at(&mut self, at: Point) -> Result<Option<Window>, Error>;

    /// The titles of visible windows.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] past `limit`, or a failed query.
    fn windows(&mut self, limit: Duration) -> Result<Vec<String>, Error>;

    /// The labelled buttons in visible windows.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] past `limit`, or a failed query.
    fn buttons(&mut self, limit: Duration) -> Result<Vec<Control>, Error>;

    /// The app launchers on screen by name and centre: the Dock on macOS, the taskbar or panel elsewhere.
    ///
    /// # Errors
    ///
    /// A failed query.
    fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error>;

    /// Brings `app` to the front, reporting whether it is there yet.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] past `limit`, or an app outside the platform's reach.
    fn focus(&mut self, app: &AppName, limit: Duration) -> Result<bool, Error>;

    /// Runs `command` in the platform's shell, reporting whether it succeeded.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] past `limit`, or a shell that fails to start.
    fn shell(&mut self, command: &ShellCommand, limit: Duration) -> Result<bool, Error>;

    /// Saves the screen to `path` as PNG, silently.
    ///
    /// # Errors
    ///
    /// Fails if the capture fails.
    fn screenshot(&mut self, path: &Path) -> Result<(), Error>;
}

/// Captures the screen into a file whose frames carry [`Recorder::clock`] times. Each OS has one implementation.
pub trait Recorder {
    /// Starts capturing into `out`.
    ///
    /// # Errors
    ///
    /// Fails if capture fails to start.
    fn start(&mut self, out: &Path) -> Result<(), CaptureError>;

    /// Confirms capture is still running.
    ///
    /// # Errors
    ///
    /// Fails once capture has stopped on its own.
    fn check(&mut self) -> Result<(), CaptureError>;

    /// Ends capture, leaving a complete file.
    ///
    /// # Errors
    ///
    /// Fails if capture ends with an error.
    fn stop(&mut self) -> Result<(), CaptureError>;

    /// Ends capture at once, leaving the partial file to inspect.
    fn abort(&mut self);

    /// Now, on the clock the captured frames carry.
    fn clock(&self) -> Duration;

    /// The file extension of the capture, e.g. `mkv`.
    fn raw_extension(&self) -> &'static str;
}

/// Why capture failed.
pub use crate::recorder::Error as CaptureError;

/// Why a step failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A program that failed to start.
    Spawn {
        /// The command line.
        command: String,
        /// The I/O error.
        detail: String,
    },
    /// A program exited unsuccessfully.
    Exit {
        /// The command line.
        command: String,
        /// Its exit code, or `None` if a signal ended it.
        code: Option<i32>,
        /// Its stderr output.
        stderr: String,
    },
    /// A step stopped because its recording ended.
    Interrupted,
    /// Text outside the keyboard layout.
    Untypable {
        /// The text.
        text: String,
        /// Why the platform failed to type it.
        detail: String,
    },
    /// A program that ran past its time limit and was stopped.
    TimedOut {
        /// The command line.
        command: String,
    },
    /// Program output in an unexpected shape.
    UnexpectedOutput {
        /// What the output describes.
        what: &'static str,
        /// The output.
        output: String,
    },
    /// A `launcher:` name missing from the launchers on screen.
    NotALauncher(String),
    /// An OS taperec has no implementation for yet, by its name.
    UnsupportedOs(&'static str),
    /// A process that lacks the OS's permission to drive the desktop.
    Untrusted,
    /// A query the desktop answers with an error: what was read, and why it failed.
    Unreadable {
        /// What the query read.
        what: &'static str,
        /// Why it failed.
        detail: String,
    },
    /// A `WaitWindow` that reached its timeout.
    WindowNotFound(String),
    /// A `WaitUntil` that reached its timeout.
    ConditionNotMet(String),
    /// A `WaitUntil` whose `failWhen` succeeded first.
    WaitFailed {
        /// The command waited for.
        command: String,
        /// The command that reported the failure.
        fail_when: String,
    },
    /// A `button:` label still missing from every window at the timeout.
    ControlNotFound(String),
    /// A `button:` under a window of another app, where a click would land on that app.
    Covered {
        /// The label.
        label: String,
        /// The app showing the button.
        app: String,
        /// The app whose window lies on top of it.
        by: String,
    },
    /// A `button:` label shown by several apps, all of them in the background.
    AmbiguousControl {
        /// The label.
        label: String,
        /// The apps showing it.
        apps: Vec<String>,
    },
    /// A `Focus` app still in the background at the timeout.
    NotFrontmost(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Describe each failure in words a tape author acts on
        match self {
            Self::Spawn { command, detail } => write!(f, "could not run `{command}`: {detail}"),
            Self::Exit {
                command,
                code: Some(code),
                stderr,
            } => write!(f, "`{command}` exited with {code}: {stderr}"),
            Self::Exit {
                command,
                code: None,
                stderr,
            } => write!(f, "`{command}` was killed: {stderr}"),
            Self::UnexpectedOutput { what, output } => {
                write!(f, "could not read {what} from {output:?}")
            }
            Self::Interrupted => write!(f, "the recording ended during the step"),
            Self::Untypable { text, detail } => write!(f, "cannot type {text:?}: {detail}"),
            Self::TimedOut { command } => write!(f, "`{command}` ran past its time limit"),
            Self::NotALauncher(name) => write!(f, "{name} is not among the launchers on screen"),
            Self::Untrusted => write!(
                f,
                "taperec needs Accessibility access to drive the desktop: allow the program that runs it in \
                 System Settings > Privacy & Security > Accessibility"
            ),
            Self::Unreadable { what, detail } => write!(f, "cannot read {what}: {detail}"),
            Self::UnsupportedOs(os) => write!(
                f,
                "taperec records on macOS so far, and renders anywhere: on {os}, render a recording with `taperec render`"
            ),
            Self::WindowNotFound(name) => write!(f, "no window matching {name:?} appeared"),
            Self::ConditionNotMet(command) => write!(f, "`{command}` never succeeded"),
            Self::WaitFailed { command, fail_when } => {
                write!(f, "`{fail_when}` reported that `{command}` cannot succeed")
            }
            Self::ControlNotFound(label) => write!(f, "no button labelled {label:?} appeared"),
            Self::AmbiguousControl { label, apps } => write!(
                f,
                "a button labelled {label:?} shows in {}; bring one to the front with `Focus`",
                apps.join(", ")
            ),
            Self::NotFrontmost(app) => write!(f, "{app} did not come to the front"),
            Self::Covered { label, app, by } => write!(
                f,
                "the button labelled {label:?} in {app} lies under a window of {by}; bring {app} to the front with `Focus`"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// A window on screen and the app it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// The app that owns it.
    pub app: String,
    /// Where it is.
    pub frame: Rect,
}

/// A labelled button somewhere on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    /// The app whose window shows it.
    pub app: String,
    /// Whether that app is in front.
    pub frontmost: bool,
    /// Its label.
    pub label: String,
    /// The centre of its frame.
    pub centre: Point,
}

/// The button labelled `label`: the frontmost app's, or the only app's showing it.
///
/// # Errors
///
/// [`Error::AmbiguousControl`] when several apps show it, all of them in the background.
pub fn pick_control(controls: &[Control], label: &str) -> Result<Option<Control>, Error> {
    let matches: Vec<&Control> = controls.iter().filter(|c| c.label == label).collect();
    // Prefer the frontmost app's button
    if let Some(front) = matches.iter().find(|c| c.frontmost) {
        return Ok(Some((*front).clone()));
    }
    let mut apps: Vec<String> = matches.iter().map(|c| c.app.clone()).collect();
    apps.sort();
    apps.dedup();
    // Pick the button of a single app, and name the apps when several show it
    match apps.len() {
        0 => Ok(None),
        1 => Ok(matches.first().map(|c| (*c).clone())),
        _ => Err(Error::AmbiguousControl {
            label: label.to_owned(),
            apps,
        }),
    }
}
