//! Tapes: YAML documents of steps, parsed into what the desktop plays.
//!
//! The JSON Schema from [`schema`] lets editors complete and check tapes while they are written.
//!
//! ```yaml
//! version: 1
//! output: open_terminal.mp4
//! steps:
//!   - set: { typingSpeed: 60ms, moveDuration: 700ms }
//!   - click: { launcher: Terminal }
//!   - waitWindow: { title: Terminal }
//!   - focus: Terminal
//!   - paste: ./install.sh
//!   - key: primary+shift+p
//!   - warp:
//!       length: 3s
//!       steps:
//!         - waitUntil: { command: command -v tool, timeout: 5m }
//!   - click: { button: Open, timeout: 2m }
//! ```

use std::fmt;
use std::time::Duration;

use crate::pace::Pace;
use crate::units::{self, Finer};

mod document;

pub use document::schema;
pub(crate) use document::{
    de_duration, de_opt_duration, ser_duration, without_defaults, DocPoint, DurationSchema, Name,
    Text,
};

/// A position on screen, in pixels from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// Pixels from the left edge.
    pub x: u32,
    /// Pixels from the top edge.
    pub y: u32,
}

/// A box on screen, in pixels from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// Its left edge.
    pub x: u32,
    /// Its top edge.
    pub y: u32,
    /// Its width.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

/// An app launcher's exact name on screen, e.g. `Terminal` or `System Settings`: a Dock item on macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherName(String);

impl LauncherName {
    /// The name as written in the tape.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

/// A modifier held during a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    /// The system's main shortcut modifier: Command on macOS, Control on Windows and Linux.
    Primary,
    /// The meta key: Command on macOS, the Windows key on Windows, Super on Linux.
    Meta,
    /// The Control key.
    Ctrl,
    /// The Alt key, called Option on macOS.
    Alt,
    /// The Shift key.
    Shift,
}

impl Modifier {
    /// Every modifier, in the order tapes list them.
    pub const ALL: [Self; 5] = [
        Self::Primary,
        Self::Meta,
        Self::Ctrl,
        Self::Alt,
        Self::Shift,
    ];

    /// The name tapes write it with.
    #[must_use]
    pub fn name(self) -> &'static str {
        // Spell the modifier as tapes write it
        match self {
            Self::Primary => "primary",
            Self::Meta => "meta",
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
            Self::Shift => "shift",
        }
    }
}

/// The key a chord presses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A named key, e.g. `return`.
    Named(&'static str),
    /// A printable ASCII character.
    Char(char),
}

/// Modifiers plus one key, e.g. `primary+shift+p` or `return`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChord {
    modifiers: Vec<Modifier>,
    key: Key,
}

impl KeyChord {
    /// The modifiers, in the order written.
    #[must_use]
    pub fn modifiers(&self) -> &[Modifier] {
        &self.modifiers
    }

    /// The key pressed while they are held.
    #[must_use]
    pub fn key(&self) -> &Key {
        &self.key
    }
}

/// `modifier+...+key`, the way tapes write it.
impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Write each modifier ahead of the key
        for modifier in &self.modifiers {
            write!(f, "{}+", modifier.name())?;
        }
        // Write the key by its name or as itself
        match self.key {
            Key::Named(name) => f.write_str(name),
            Key::Char(c) => write!(f, "{c}"),
        }
    }
}

/// A button's exact label on screen, e.g. `Open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlLabel(String);

impl ControlLabel {
    /// The label as written in the tape.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An app's name as its OS knows it, e.g. `Terminal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppName(String);

impl AppName {
    /// The app called `name`.
    #[cfg(any(test, feature = "contract"))]
    pub(crate) fn named(name: &str) -> Self {
        Self(name.to_owned())
    }

    /// The name as written in the tape.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Text a visible window's title contains, matched case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowName(String);

impl WindowName {
    /// The text to look for.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A non-empty `sh -c` command polled by `WaitUntil`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellCommand(String);

impl ShellCommand {
    /// The command line.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The default timeout of `WaitWindow` and `WaitUntil`.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(15);

/// The plain `.mp4` file name the recording is saved as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputFile(String);

impl OutputFile {
    /// The file name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where the pointer should go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An absolute screen position.
    Point(Point),
    /// The centre of an app launcher.
    Launcher(LauncherName),
    /// The centre of a button found by its label, once it appears.
    Control {
        /// The button's label.
        label: ControlLabel,
        /// The longest wait for it to appear.
        timeout: Duration,
    },
}

/// A moment's name in a tape, `[a-z0-9-]+`, for an edit file to place items against. Every recording has
/// the implicit `start` and `end`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkName(String);

impl MarkName {
    /// The mark at the first frame of every recording.
    pub const START: &'static str = "start";
    /// The mark at the last frame of every recording.
    pub const END: &'static str = "end";

    /// The name, if it is lowercase letters, digits and hyphens.
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        valid.then(|| Self(name.to_owned()))
    }

    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How far the video zooms in, in percent of the screen: 150 is 1.5×.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoomScale(u16);

impl ZoomScale {
    /// 1.5×: closer, with text still sharp in a 1920×1080 capture.
    pub const DEFAULT: Self = Self(150);

    /// The scale for a factor from 1 to 3, e.g. `1.5`.
    #[must_use]
    pub fn from_factor(factor: f64) -> Option<Self> {
        // Take the nearest whole percentage from 100 to 300 when the factor lies in range
        (100..=300_u16)
            .find(|percent| (f64::from(*percent) - factor * 100.0).abs() <= 0.5)
            .map(Self)
    }

    /// The scale in percent.
    #[must_use]
    pub fn percent(self) -> u16 {
        self.0
    }
}

/// One action of a tutorial, run in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Pause between keystrokes for following `Type` steps.
    TypingSpeed(Duration),
    /// Time following pointer moves take.
    MoveDuration(Duration),
    /// Wait for a while.
    Sleep(Duration),
    /// Glide the pointer to a target.
    MoveTo(Target),
    /// Glide the pointer to a target and left-click.
    Click(Target),
    /// Wait until a visible window's title contains the text.
    WaitWindow {
        /// Text the title contains.
        name: WindowName,
        /// The longest wait.
        timeout: Duration,
    },
    /// Bring an app to the front and wait until it is.
    Focus {
        /// The app.
        app: AppName,
        /// The longest wait.
        timeout: Duration,
    },
    /// Wait until a shell command succeeds.
    WaitUntil {
        /// Command polled with `sh -c`.
        command: ShellCommand,
        /// Command whose success ends the wait as failed.
        fail_when: Option<ShellCommand>,
        /// The longest wait.
        timeout: Duration,
    },
    /// Start of a stretch compressed into `length` in the final video.
    Warp {
        /// Length in the final video.
        length: Duration,
    },
    /// End of the current warp.
    EndWarp,
    /// Type text keystroke by keystroke.
    Type(String),
    /// Put text on the clipboard and paste it with a single keystroke.
    Paste(String),
    /// Start a chapter from here on, announced in focus while the video holds, then shown at the bottom left.
    /// An empty title ends it.
    Chapter(String),
    /// Announce what comes next in focus while the video holds, with the keys a shortcut right after it
    /// presses.
    Caption(String),
    /// Zoom the video onto a target from here on, or back to the full screen with `None`.
    Zoom(Option<(Target, ZoomScale)>),
    /// Press a key chord.
    Key(KeyChord),
    /// Name this moment, and with a target, the position it is found at.
    Mark {
        /// The name an edit file refers to.
        name: MarkName,
        /// Where on screen, located like a click target.
        at: Option<Target>,
    },
}

/// A parsed tutorial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tape {
    /// Where the recording goes.
    pub output: OutputFile,
    /// What happens on screen.
    pub steps: Vec<Step>,
    /// The edit file applied when rendering, relative to the tape.
    pub edit: Option<String>,
    /// How long explanations hold the video, and how still stretches are squeezed.
    pub pace: Pace,
}

/// Why a value in a tape is malformed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ValueError {
    /// A malformed duration.
    Duration(String),
    /// A malformed key chord.
    Key(String),
    /// A chord holding `fn`, a key only Mac keyboards have.
    Fn(String),
    /// A chord pressing a key only Mac keyboards have.
    MacOnlyKey(String),
    /// A malformed output file name.
    Output(String),
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Show the expected form next to the value given
        match self {
            Self::Duration(value) => write!(
                f,
                "expected a duration like `500ms`, `1.5s` or `2m`, got `{value}`"
            ),
            Self::Key(value) => write!(
                f,
                "expected keys like `return` or `primary+shift+p`, got `{value}`"
            ),
            Self::MacOnlyKey(value) => write!(
                f,
                "`{value}` presses a key only Mac keyboards have, and tapes name keys every keyboard has"
            ),
            Self::Fn(value) => write!(
                f,
                "`{value}` holds `fn`, which only Mac keyboards have. Name the key it reaches instead, such as \
                 `home`, `end`, `page-up`, `page-down`, `fwd-delete` or `f5`"
            ),
            Self::Output(value) => write!(
                f,
                "expected a plain file name ending in `.mp4`, got `{value}`"
            ),
        }
    }
}

/// Where in a tape a problem lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    /// A 1-based position in the YAML text.
    Position {
        /// The line.
        line: u64,
        /// The column.
        column: u64,
    },
    /// A step or item by its path, e.g. `steps[2].warp.steps[0]` or `tracks.speed[1].from`.
    Step(String),
    /// The tape as a whole.
    Document,
}

/// Why a tape is invalid, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Where the problem lies.
    pub at: Where,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Lead with where the problem lies
        match &self.at {
            Where::Position { line, column } => {
                write!(f, "line {line}, column {column}: {}", self.message)
            }
            Where::Step(path) => write!(f, "{path}: {}", self.message),
            Where::Document => self.message.fmt(f),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parses a YAML tape.
///
/// # Errors
///
/// The first problem found, at its line and column or step path.
pub fn parse(source: &str) -> Result<Tape, ParseError> {
    let document: document::Document =
        serde_saphyr::from_str(source).map_err(|e| yaml_error(&e))?;
    document.lower().map_err(|violation| ParseError {
        at: Where::Step(violation.path),
        message: violation.message.to_owned(),
    })
}

/// A YAML or shape error, with its position when the parser knows it.
pub(crate) fn yaml_error(error: &serde_saphyr::Error) -> ParseError {
    let options = serde_saphyr::render_options! { snippets: serde_saphyr::SnippetMode::Off };
    let mut message = error.render_with_options(options);
    let at = error
        .location()
        .map_or(Where::Document, |location| Where::Position {
            line: location.line(),
            column: location.column(),
        });
    // Keep the position in `at` alone and drop the copy the parser appends
    if let Where::Position { line, column } = at {
        let suffix = format!(" at line {line}, column {column}");
        // Trim the message when it ends in that copy
        if let Some(stripped) = message.strip_suffix(&suffix) {
            message = stripped.to_owned();
        }
    }
    ParseError { at, message }
}

/// A duration such as `500ms`, `1.5s` or `2m`, if well-formed.
pub(crate) fn parse_duration(value: &str) -> Option<Duration> {
    duration(value).ok()
}

/// Parses `<int>ms`, `<decimal>s` or `<decimal>m` exactly.
fn duration(value: &str) -> Result<Duration, ValueError> {
    let bad = || ValueError::Duration(value.into());
    // Read milliseconds as a whole number
    if let Some(millis) = value.strip_suffix("ms") {
        return units::natural(millis)
            .map(Duration::from_millis)
            .ok_or_else(bad);
    }
    // Read minutes as an exact decimal
    if let Some(minutes) = value.strip_suffix('m') {
        return units::seconds(minutes, Finer::Reject)
            .and_then(|d| d.checked_mul(60))
            .ok_or_else(bad);
    }
    value
        .strip_suffix('s')
        .and_then(|seconds| units::seconds(seconds, Finer::Reject))
        .ok_or_else(bad)
}

/// Keys only Mac keyboards have, which tapes leave out so every tape plays on every system.
const MAC_ONLY_KEYS: [&str; 6] = [
    "brightness-down",
    "brightness-up",
    "keys-light-down",
    "keys-light-toggle",
    "keys-light-up",
    "num-clear",
];

/// Named keys tapes may press, each one a key every keyboard has.
pub(crate) const NAMED_KEYS: [&str; 53] = [
    "return",
    "enter",
    "esc",
    "tab",
    "space",
    "delete",
    "fwd-delete",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "f13",
    "f14",
    "f15",
    "f16",
    "arrow-up",
    "arrow-down",
    "arrow-left",
    "arrow-right",
    "home",
    "end",
    "page-up",
    "page-down",
    "num-0",
    "num-1",
    "num-2",
    "num-3",
    "num-4",
    "num-5",
    "num-6",
    "num-7",
    "num-8",
    "num-9",
    "num-equals",
    "num-divide",
    "num-multiply",
    "num-minus",
    "num-plus",
    "num-enter",
    "mute",
    "volume-up",
    "volume-down",
    "play-pause",
    "play-previous",
    "play-next",
];

/// Parses `[modifier+]...key`: distinct modifiers, then a named key or one printable character.
/// The chord written as `value` in a tape, e.g. `primary+shift+p`.
#[cfg(any(test, feature = "contract"))]
pub(crate) fn chord(value: &str) -> Option<KeyChord> {
    key_chord(value).ok()
}

fn key_chord(value: &str) -> Result<KeyChord, ValueError> {
    let bad = || ValueError::Key(value.into());
    let mut parts: Vec<&str> = value.split('+').collect();
    let last = parts.pop().ok_or_else(bad)?;
    let mut modifiers = Vec::with_capacity(parts.len());
    // Take each part before the key as a modifier
    for part in parts {
        // Refuse `fn` with the keys it reaches
        if part == "fn" {
            return Err(ValueError::Fn(value.into()));
        }
        // Know the modifier by its name
        let modifier = Modifier::ALL
            .into_iter()
            .find(|m| m.name() == part)
            .ok_or_else(bad)?;
        // Hold each modifier once
        if modifiers.contains(&modifier) {
            return Err(bad());
        }
        modifiers.push(modifier);
    }
    // Refuse a key only Mac keyboards have
    if MAC_ONLY_KEYS.contains(&last) {
        return Err(ValueError::MacOnlyKey(value.into()));
    }
    // Take a named key first
    let key = if let Some(name) = NAMED_KEYS.iter().find(|name| **name == last) {
        Key::Named(name)
    } else {
        // Take a single printable character otherwise
        let mut chars = last.chars();
        // Accept exactly one character
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_graphic() && c != '+' => Key::Char(c),
            _ => return Err(bad()),
        }
    };
    Ok(KeyChord { modifiers, key })
}

fn output_file(value: &str) -> Result<OutputFile, ValueError> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    let valid = value
        .strip_suffix(".mp4")
        .is_some_and(|stem| !stem.is_empty())
        && !value.starts_with('.')
        && value.bytes().all(plain);
    // Keep a plain `.mp4` name
    if valid {
        Ok(OutputFile(value.into()))
    } else {
        // Report any other name
        Err(ValueError::Output(value.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{
        APP, BUTTON, CAPTION, CHAPTER, EDIT_FILE, OUTPUT, PROGRAM, REPOSITORY, TYPED, WINDOW,
    };

    /// A duration of `n` milliseconds.
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Wraps YAML step items into a tape.
    fn tape(items: &str) -> String {
        format!("version: 1\noutput: {OUTPUT}\nsteps:\n{items}")
    }

    /// The steps of a tape made of `items`.
    fn steps(items: &str) -> Vec<Step> {
        parse(&tape(items)).unwrap().steps
    }

    /// The parse error of a tape made of `items`.
    fn error(items: &str) -> ParseError {
        parse(&tape(items)).unwrap_err()
    }

    /// A place at the step `path`.
    fn at_step(path: &str) -> Where {
        Where::Step(path.into())
    }

    // Every kind of step parses into its typed form.
    #[test]
    fn parses_every_step() {
        let source = format!(
            "
version: 1
output: {OUTPUT}
steps:
  - set: {{ typingSpeed: 60ms, moveDuration: 0.7s }}
  - sleep: 1.5s
  - moveTo: {{ point: {{ x: 960, y: 540 }} }}
  - click: {{ launcher: {APP} }}
  - waitWindow: {{ title: {WINDOW} }}
  - focus: {APP}
  - type: {TYPED}
  - paste: git clone {REPOSITORY}
  - key: meta+shift+p
  - waitUntil: {{ command: command -v {PROGRAM}, timeout: 5m }}
  - click: {{ button: {BUTTON}, timeout: 2m }}
"
        );
        assert_eq!(
            parse(&source).unwrap(),
            Tape {
                output: OutputFile(OUTPUT.into()),
                steps: vec![
                    Step::TypingSpeed(ms(60)),
                    Step::MoveDuration(ms(700)),
                    Step::Sleep(ms(1500)),
                    Step::MoveTo(Target::Point(Point { x: 960, y: 540 })),
                    Step::Click(Target::Launcher(LauncherName(APP.into()))),
                    Step::WaitWindow {
                        name: WindowName(WINDOW.into()),
                        timeout: DEFAULT_WAIT,
                    },
                    Step::Focus {
                        app: AppName(APP.into()),
                        timeout: DEFAULT_WAIT,
                    },
                    Step::Type(TYPED.into()),
                    Step::Paste(format!("git clone {REPOSITORY}")),
                    Step::Key(KeyChord {
                        modifiers: vec![Modifier::Meta, Modifier::Shift],
                        key: Key::Char('p'),
                    }),
                    Step::WaitUntil {
                        command: ShellCommand(format!("command -v {PROGRAM}")),
                        fail_when: None,
                        timeout: ms(300_000),
                    },
                    Step::Click(Target::Control {
                        label: ControlLabel(BUTTON.into()),
                        timeout: ms(120_000),
                    }),
                ],
                edit: None,
                pace: Pace::default(),
            }
        );
    }

    // A mark names a moment once and may record a position.
    #[test]
    fn marks_name_moments_once_and_may_record_a_position() {
        assert_eq!(
            parse(&format!("version: 1\noutput: {OUTPUT}\nedit: {EDIT_FILE}\nsteps:\n  - mark: built\n  - warp: {{ length: 1s, steps: [mark: {{ name: results-2, at: {{ button: {BUTTON} }} }}] }}\n"))
                .unwrap(),
            Tape {
                output: OutputFile(OUTPUT.into()),
                steps: vec![
                    Step::Mark {
                        name: MarkName("built".into()),
                        at: None,
                    },
                    Step::Warp {
                        length: ms(1000),
                    },
                    Step::Mark {
                        name: MarkName("results-2".into()),
                        at: Some(Target::Control {
                            label: ControlLabel(BUTTON.into()),
                            timeout: DEFAULT_WAIT,
                        }),
                    },
                    Step::EndWarp,
                ],
                edit: Some(EDIT_FILE.into()),
                pace: Pace::default(),
            }
        );
        assert_eq!(
            error("  - mark: a\n  - warp: { length: 1s, steps: [mark: a] }\n"),
            ParseError {
                at: at_step("steps[1].warp.steps[0]"),
                message: "a mark's name must be unique in its tape".into(),
            }
        );
        // Reject every reserved name and every name outside the naming rules
        for bad in ["Built", "start", "end", "a b", "\"\""] {
            assert!(
                matches!(
                    error(&format!("  - mark: {bad}\n")).at,
                    Where::Position { .. }
                ),
                "{bad}"
            );
        }
        assert_eq!(
            error("  - mark: { name: a, at: {} }\n").at,
            at_step("steps[0]")
        );
    }

    // A tape sets its pace, keeps the default otherwise, and meets an error at a pace too short.
    #[test]
    fn a_tape_sets_its_pace() {
        let tape = parse(&format!(
            "version: 1\noutput: {OUTPUT}\npace: {{ title: 3s, still: off }}\nsteps: []\n"
        ))
        .unwrap();
        assert_eq!(
            tape.pace,
            Pace {
                title: ms(3000),
                still: crate::pace::Still::Off,
                ..Pace::default()
            }
        );
        let err = parse(&format!(
            "version: 1\noutput: {OUTPUT}\npace: {{ caption: 200ms }}\nsteps: []\n"
        ))
        .unwrap_err();
        assert_eq!(err.at, Where::Step("pace.caption".into()), "{err}");
        // Overlays sit in fixed places, so a tape names no `bar`
        let err = parse(&format!(
            "version: 1\noutput: {OUTPUT}\nbar: {{ at: top }}\nsteps: []\n"
        ))
        .unwrap_err();
        assert!(matches!(err.at, Where::Position { line: 3, .. }), "{err}");
        assert!(err.message.contains("bar"), "{err}");
    }

    // A caption announces the next step, and an explanation sits outside warps, which play too fast to hold.
    #[test]
    fn captions_announce_steps_outside_warps() {
        let played = steps(&format!("  - caption: {CAPTION}\n  - key: primary+l\n"));
        assert_eq!(played[0], Step::Caption(CAPTION.into()));
        assert!(matches!(played[1], Step::Key(_)), "{played:?}");
        // Point at each explanation inside a warp
        for explanation in [format!("caption: {CAPTION}"), format!("chapter: {CHAPTER}")] {
            let err = error(&format!(
                "  - warp: {{ length: 1s, steps: [{explanation}] }}\n"
            ));
            assert_eq!(err.at, at_step("steps[0].warp.steps[0]"), "{err}");
        }
        assert_eq!(
            error("  - caption: \"\"\n").at,
            Where::Position {
                line: 4,
                column: 14
            }
        );
    }

    // YAML quoting and comments carry over into the steps.
    #[test]
    fn yaml_quoting_and_comments_carry_over() {
        assert_eq!(
            steps("  # a comment\n  - type: \"say \\\"hi\\\" \\\\ bye\\n\"\n  - type: 'it''s'\n"),
            vec![
                Step::Type("say \"hi\" \\ bye\n".into()),
                Step::Type("it's".into())
            ]
        );
    }

    // Unknown steps and fields point at their line.
    #[test]
    fn unknown_steps_and_fields_point_at_their_line() {
        let err = error("  - sleep: 1s\n  - jump: 3\n");
        assert!(matches!(err.at, Where::Position { line: 5, .. }), "{err}");
        assert!(err.message.contains("jump"), "{err}");
        let err = error("  - waitWindow: { title: x, wait: 2s }\n");
        assert!(matches!(err.at, Where::Position { line: 4, .. }), "{err}");
        assert!(err.message.contains("wait"), "{err}");
        // A warp marks itself by an icon and its real time, so a label is a field it lacks
        let err = error("  - warp: { label: x, length: 1s, steps: [] }\n");
        assert!(matches!(err.at, Where::Position { line: 4, .. }), "{err}");
        assert!(err.message.contains("label"), "{err}");
    }

    // A malformed duration points at its line and names itself.
    #[test]
    fn rejects_bad_durations() {
        // Point every malformed duration at its line
        for bad in ["fast", "3", "-1s", "1.5ms", "s", "1h", ""] {
            let err = error(&format!("  - sleep: \"{bad}\"\n"));
            assert!(
                matches!(err.at, Where::Position { line: 4, .. }),
                "{bad}: {err}"
            );
            assert!(
                err.message
                    .contains(&ValueError::Duration(bad.into()).to_string()),
                "{bad}: {err}"
            );
        }
    }

    // Durations take minutes.
    #[test]
    fn durations_take_minutes() {
        assert_eq!(
            steps("  - sleep: 2m\n  - sleep: 1.5m\n"),
            vec![Step::Sleep(ms(120_000)), Step::Sleep(ms(90_000))]
        );
    }

    // A malformed key chord names itself in the error.
    #[test]
    fn rejects_bad_keys() {
        // Name every malformed chord in its error
        for bad in [
            "meta+",
            "+p",
            "meta++p",
            "Return",
            "ctrl+shift",
            "meta+meta+a",
            "cmd+a",
            "hyper+a",
            "ab",
            "meta+é",
        ] {
            let err = error(&format!("  - key: \"{bad}\"\n"));
            assert!(
                err.message
                    .contains(&ValueError::Key(bad.into()).to_string()),
                "{bad}: {err}"
            );
        }
    }

    // A chord with `fn` is refused on every OS and names the keys a tape writes instead.
    #[test]
    fn refuses_fn_and_names_the_keys_it_reaches() {
        let err = error("  - key: fn+arrow-left\n");
        assert!(
            err.message
                .contains(&ValueError::Fn("fn+arrow-left".into()).to_string()),
            "{err}"
        );
        assert!(err.message.contains("`home`"), "{err}");
    }

    // A chord with a key only Mac keyboards have is refused on every system.
    #[test]
    fn refuses_keys_only_mac_keyboards_have() {
        // Name each Mac-only key in its error
        for key in MAC_ONLY_KEYS {
            let chord = format!("shift+{key}");
            let err = error(&format!("  - key: {chord}\n"));
            assert!(
                err.message
                    .contains(&ValueError::MacOnlyKey(chord.clone()).to_string()),
                "{chord}: {err}"
            );
        }
    }

    // An output must be a plain MP4 file name.
    #[test]
    fn rejects_bad_outputs() {
        // Name every unusable output path in its error
        for bad in ["demo.mov", "dir/demo.mp4", ".mp4", "../demo.mp4"] {
            let err = parse(&format!("version: 1\noutput: \"{bad}\"\nsteps: []\n")).unwrap_err();
            assert!(
                err.message
                    .contains(&ValueError::Output(bad.into()).to_string()),
                "{bad}: {err}"
            );
        }
    }

    // A tape needs version 1, an output and steps.
    #[test]
    fn requires_version_output_and_steps() {
        let err = parse(&format!("output: {OUTPUT}\nsteps: []\n")).unwrap_err();
        assert!(err.message.contains("version"), "{err}");
        let err = parse(&format!("version: 2\noutput: {OUTPUT}\nsteps: []\n")).unwrap_err();
        assert!(matches!(err.at, Where::Position { line: 1, .. }), "{err}");
        assert!(err.message.contains("reads version 1"), "{err}");
        let err = parse("version: 1\nsteps: []\n").unwrap_err();
        assert!(err.message.contains("output"), "{err}");
        let err = parse(&format!("version: 1\noutput: {OUTPUT}\n")).unwrap_err();
        assert!(err.message.contains("steps"), "{err}");
    }

    // Names, commands and labels hold more than whitespace.
    #[test]
    fn names_must_not_be_empty() {
        // Reject every blank name
        for items in [
            "  - focus: \"\"\n",
            "  - waitWindow: { title: \" \" }\n",
            "  - waitUntil: { command: \"\" }\n",
            "  - waitUntil: { command: x, failWhen: \"\" }\n",
            "  - click: { button: \"\" }\n",
        ] {
            let err = error(items);
            assert!(err.message.contains("must not be empty"), "{items}: {err}");
        }
    }

    // A command wait takes a failure check under its camel-case name.
    #[test]
    fn wait_until_takes_a_failure_check() {
        assert_eq!(
            steps("  - waitUntil: { command: test -f ok, failWhen: test -f broken }\n"),
            vec![Step::WaitUntil {
                command: ShellCommand("test -f ok".into()),
                fail_when: Some(ShellCommand("test -f broken".into())),
                timeout: DEFAULT_WAIT,
            }]
        );
        let err = error("  - waitUntil: { command: x, fail_when: y }\n");
        assert!(err.message.contains("unknown field"), "{err}");
    }

    // A text step sets what shows or clears it, on a single line.
    #[test]
    fn text_sets_or_clears_what_shows() {
        assert_eq!(
            steps(&format!("  - chapter: {CHAPTER}\n  - chapter: \"\"\n")),
            vec![Step::Chapter(CHAPTER.into()), Step::Chapter(String::new())]
        );
        let err = error("  - chapter: \"one\\ntwo\"\n");
        assert!(err.message.contains("control characters"), "{err}");
    }

    // A zoom goes onto a target at a scale or turns off.
    #[test]
    fn zoom_onto_a_target_or_off() {
        assert_eq!(
            steps(&format!("  - zoom: {{ point: {{ x: 400, y: 300 }} }}\n  - zoom: {{ button: {BUTTON}, scale: 2 }}\n  - zoom: off\n")),
            vec![
                Step::Zoom(Some((Target::Point(Point { x: 400, y: 300 }), ZoomScale::DEFAULT))),
                Step::Zoom(Some((
                    Target::Control {
                        label: ControlLabel(BUTTON.into()),
                        timeout: DEFAULT_WAIT,
                    },
                    ZoomScale(200),
                ))),
                Step::Zoom(None),
            ]
        );
        // Reject every zoom of an unknown form or a scale out of range
        for bad in [
            "  - zoom: { point: { x: 1, y: 1 }, scale: 4 }\n",
            "  - zoom: on\n",
            "  - zoom: {}\n",
        ] {
            assert!(
                parse(&format!("version: 1\noutput: {OUTPUT}\nsteps:\n{bad}")).is_err(),
                "{bad}"
            );
        }
    }

    // A target takes exactly one kind, and only a button takes a timeout.
    #[test]
    fn targets_take_exactly_one_kind() {
        assert_eq!(error("  - click: {}\n").at, at_step("steps[0]"));
        assert_eq!(
            error(&format!(
                "  - click: {{ launcher: {APP}, button: {BUTTON} }}\n"
            )),
            ParseError {
                at: at_step("steps[0]"),
                message: "a target takes exactly one of `point`, `launcher` or `button`".into(),
            }
        );
        assert_eq!(
            error(&format!(
                "  - sleep: 1s\n  - moveTo: {{ launcher: {APP}, timeout: 2s }}\n"
            )),
            ParseError {
                at: at_step("steps[1]"),
                message: "`timeout` only applies to a `button` target".into(),
            }
        );
    }

    // A button waits the default time unless the tape names one.
    #[test]
    fn buttons_wait_fifteen_seconds_unless_told() {
        assert_eq!(
            steps("  - click: { button: Reopen in Container }\n"),
            vec![Step::Click(Target::Control {
                label: ControlLabel("Reopen in Container".into()),
                timeout: DEFAULT_WAIT,
            })]
        );
    }

    // A warp wraps its steps between a start and an end marker.
    #[test]
    fn warps_nest_their_steps() {
        let items =
            "  - warp:\n      length: 5s\n      steps:\n        - sleep: 1s\n  - sleep: 2s\n";
        assert_eq!(
            steps(items),
            vec![
                Step::Warp { length: ms(5000) },
                Step::Sleep(ms(1000)),
                Step::EndWarp,
                Step::Sleep(ms(2000)),
            ]
        );
    }

    // A warp sits at the top level and lasts longer than zero.
    #[test]
    fn rejects_bad_warps() {
        let nested = "  - warp:\n      length: 1s\n      steps:\n        - warp: { length: 1s, steps: [] }\n";
        assert_eq!(
            error(nested),
            ParseError {
                at: at_step("steps[0].warp.steps[0]"),
                message: "a warp cannot sit inside another warp".into(),
            }
        );
        assert_eq!(
            error("  - warp: { length: 0s, steps: [] }\n"),
            ParseError {
                at: at_step("steps[0]"),
                message: "a warp must last longer than zero".into(),
            }
        );
    }

    // A set step takes at least one speed.
    #[test]
    fn set_needs_a_speed() {
        assert_eq!(
            steps("  - set: { moveDuration: 1s }\n"),
            vec![Step::MoveDuration(ms(1000))]
        );
        assert_eq!(error("  - set: {}\n").at, at_step("steps[0]"));
    }

    // An error reads with its place in front.
    #[test]
    fn errors_read_with_their_place() {
        let positioned = ParseError {
            at: Where::Position { line: 3, column: 9 },
            message: "unknown field".into(),
        };
        assert_eq!(positioned.to_string(), "line 3, column 9: unknown field");
        assert_eq!(
            error("  - set: {}\n").to_string(),
            "steps[0]: `set` needs `typingSpeed` or `moveDuration`"
        );
    }

    // Key chords parse into modifiers and a key.
    #[test]
    fn key_chords_parse_modifiers_and_key() {
        let chord =
            |modifiers: Vec<Modifier>, key: Key| vec![Step::Key(KeyChord { modifiers, key })];
        assert_eq!(
            steps("  - key: return\n"),
            chord(vec![], Key::Named("return"))
        );
        assert_eq!(
            steps("  - key: meta+space\n"),
            chord(vec![Modifier::Meta], Key::Named("space"))
        );
        assert_eq!(steps("  - key: f12\n"), chord(vec![], Key::Named("f12")));
        assert_eq!(
            steps("  - key: ctrl+alt+meta+arrow-left\n"),
            chord(
                vec![Modifier::Ctrl, Modifier::Alt, Modifier::Meta],
                Key::Named("arrow-left")
            )
        );
        assert_eq!(steps("  - key: a\n"), chord(vec![], Key::Char('a')));
        assert_eq!(
            steps("  - key: \"shift+1\"\n"),
            chord(vec![Modifier::Shift], Key::Char('1'))
        );
    }

    // The primary modifier stays primary until the platform maps it.
    #[test]
    fn primary_stays_primary_until_the_platform() {
        assert_eq!(
            steps("  - key: primary+shift+p\n"),
            vec![Step::Key(KeyChord {
                modifiers: vec![Modifier::Primary, Modifier::Shift],
                key: Key::Char('p'),
            })]
        );
        assert_eq!(Modifier::Primary.name(), "primary");
    }

    // Key chords expose their modifiers and key and print as the tape wrote them.
    #[test]
    fn key_chords_expose_modifiers_and_key() {
        // Take the chord of the single key step
        let Step::Key(chord) = &steps("  - key: ctrl+alt+meta+arrow-left\n")[0] else {
            panic!("not a key step");
        };
        assert_eq!(
            chord.modifiers(),
            [Modifier::Ctrl, Modifier::Alt, Modifier::Meta]
        );
        assert_eq!(chord.key(), &Key::Named("arrow-left"));
        assert_eq!(chord.to_string(), "ctrl+alt+meta+arrow-left");
    }

    // The committed schema matches the generated one.
    #[test]
    fn committed_schema_is_current() {
        assert_eq!(
            include_str!("../schema/taperec.schema.json"),
            schema(),
            "regenerate with cargo run -q -- schema > schema/taperec.schema.json"
        );
    }

    // The schema's key chord pattern takes the modifiers the parser takes, and refuses the rest.
    #[test]
    fn schema_key_chords_take_the_parser_modifiers() {
        let schema: serde_json::Value = serde_json::from_str(&schema()).unwrap();
        let pattern = schema["$defs"]["KeyChord"]["anyOf"][1]["pattern"]
            .as_str()
            .expect("a key chord pattern");
        let pattern = regex::Regex::new(pattern).unwrap();
        // Match the chords the parser takes
        for good in ["meta+shift+p", "primary+k", "ctrl+alt+arrow-left", "return"] {
            assert!(pattern.is_match(good), "{good}");
            assert!(key_chord(good).is_ok(), "{good}");
        }
        // Refuse the chords the parser refuses
        for bad in ["cmd+a", "fn+f5", "hyper+x"] {
            assert!(!pattern.is_match(bad), "{bad}");
            assert!(key_chord(bad).is_err(), "{bad}");
        }
    }

    // The schema offers each target kind, and every step fits every OS taperec records on.
    #[test]
    fn schema_offers_target_kinds_for_every_os() {
        let schema = schema();
        assert!(schema.contains("\"launcher\""), "{schema}");
        assert!(!schema.contains("x-platforms"), "{schema}");
        assert!(schema.contains("\"oneOf\""), "{schema}");
        assert!(
            schema.contains("\"primary+shift+p\"") || schema.contains("primary"),
            "{schema}"
        );
    }
}
