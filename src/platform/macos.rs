//! macOS through the `taperec-desktop` helper, `sh` and `screencapture`.

use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::RecorderChoice;
use super::{CaptureError, Control, Error, Platform, Recorder, Shortcut};
use crate::process::{Output, Runner, SystemRunner};
use crate::recorder::{self, Recording};
use crate::tape::{AppName, Key, KeyChord, Modifier, Point, Rect, ShellCommand};
use crate::units;

/// The Swift helper that drives input and reads the screen (`tools/desktop`).
const HELPER: &str = "taperec-desktop";
/// What the helper prints once the first frame is written.
const RECORDING: &str = "recording";
/// How long screen capture may take to start.
const RECORDING_LIMIT: Duration = Duration::from_secs(30);
/// How long one input or query may take, far beyond the milliseconds it needs, so a stuck helper ends the tape
/// with its failure screenshot.
const ACTION_LIMIT: Duration = Duration::from_secs(10);
/// How long a screenshot may take.
const SCREENSHOT_LIMIT: Duration = Duration::from_secs(30);
/// The helper's exit code for a character outside the keyboard layout.
const UNTYPABLE: i32 = 3;

/// macOS driven by the desktop helper and system tools through a [`Runner`].
pub struct Helper<R: Runner> {
    runner: R,
}

impl<R: Runner> Helper<R> {
    /// macOS through `runner`.
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    /// Consumes the platform, returning its runner.
    pub fn into_runner(self) -> R {
        self.runner
    }

    /// Whether this Mac encodes H.264 in hardware, which makes `ScreenCaptureKit` capture the cheaper one.
    ///
    /// # Errors
    ///
    /// Fails if the helper fails to answer.
    pub fn hardware_encoder(&mut self) -> Result<bool, Error> {
        let output = self.helper(&["encoder"], ACTION_LIMIT)?.stdout;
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
pub type Native = Helper<SystemRunner>;

/// The macOS screen recorder.
pub type NativeRecorder = ScreenRecorder;

/// The macOS desktop and the recorder `choice` names. `Auto` picks `ScreenCaptureKit` where the Mac encodes
/// H.264 in hardware, as software encoding in `VideoToolbox` costs about three times libx264's CPU.
///
/// # Errors
///
/// A failed encoder query.
pub fn native(choice: RecorderChoice) -> Result<(Native, NativeRecorder), Error> {
    let mut desktop = Helper::new(SystemRunner::default());
    // Follow the user's choice, and ask the Mac for its encoder on `Auto`
    let screencapturekit = match choice {
        RecorderChoice::Ffmpeg => false,
        RecorderChoice::ScreenCaptureKit => true,
        RecorderChoice::Auto => desktop.hardware_encoder()?,
    };
    let capture = if screencapturekit {
        Capture::ScreenCaptureKit
    } else {
        // Capture with ffmpeg otherwise
        Capture::Ffmpeg
    };
    Ok((desktop, ScreenRecorder::new(capture)))
}

impl<R: Runner> Platform for Helper<R> {
    fn sleep(&mut self, duration: Duration) {
        self.runner.sleep(duration);
    }

    fn elapsed(&mut self) -> Duration {
        self.runner.elapsed()
    }

    /// Reads the pointer's `x<TAB>y`.
    fn pointer(&mut self) -> Result<Point, Error> {
        let output = self.helper(&["pointer"], ACTION_LIMIT)?.stdout;
        let point = output.trim_end().split_once('\t').and_then(|(x, y)| {
            Some(Point {
                x: units::natural(x)?,
                y: units::natural(y)?,
            })
        });
        point.ok_or(Error::UnexpectedOutput {
            what: "pointer location",
            output,
        })
    }

    fn move_to(&mut self, point: Point) -> Result<(), Error> {
        let (x, y) = (point.x.to_string(), point.y.to_string());
        self.helper(&["move", &x, &y], ACTION_LIMIT).map(drop)
    }

    fn click(&mut self) -> Result<(), Error> {
        self.helper(&["click"], ACTION_LIMIT).map(drop)
    }

    fn key(&mut self, chord: &KeyChord) -> Result<(), Error> {
        self.helper(&["key", &chord.to_string()], ACTION_LIMIT)
            .map(drop)
    }

    fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String> {
        shortcut_labels(shortcut)
    }

    /// Types `text` in one helper run, its limit stretched by the time the keystrokes take.
    fn type_text(&mut self, text: &str, delay: Duration) -> Result<(), Error> {
        let beats = u32::try_from(text.chars().count().saturating_sub(1)).unwrap_or(u32::MAX);
        let limit = ACTION_LIMIT.saturating_add(delay.saturating_mul(beats));
        let delay_ms = delay.as_millis().to_string();
        // Name the text when a character falls outside the keyboard layout
        match self.helper(&["type", text, &delay_ms], limit) {
            Err(Error::Exit {
                code: Some(UNTYPABLE),
                stderr,
                ..
            }) => Err(Error::Untypable {
                text: text.to_owned(),
                detail: stderr.trim().to_owned(),
            }),
            result => result.map(drop),
        }
    }

    fn paste(&mut self, text: &str) -> Result<(), Error> {
        self.helper(&["paste", text], ACTION_LIMIT).map(drop)
    }

    fn windows(&mut self, limit: Duration) -> Result<Vec<String>, Error> {
        let output = self.helper(&["windows"], limit)?;
        Ok(output.stdout.lines().map(str::to_owned).collect())
    }

    fn window_at(&mut self, at: Point) -> Result<Option<Rect>, Error> {
        let (x, y) = (at.x.to_string(), at.y.to_string());
        parse_window(self.helper(&["window-at", &x, &y], ACTION_LIMIT)?.stdout)
    }

    fn buttons(&mut self, limit: Duration) -> Result<Vec<Control>, Error> {
        let output = self.helper(&["buttons"], limit)?.stdout;
        parse_controls(&output).ok_or(Error::UnexpectedOutput {
            what: "on-screen buttons",
            output,
        })
    }

    fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
        let output = self.helper(&["dock"], ACTION_LIMIT)?.stdout;
        parse_dock(&output).ok_or(Error::UnexpectedOutput {
            what: "Dock items",
            output,
        })
    }

    fn focus(&mut self, app: &AppName, limit: Duration) -> Result<bool, Error> {
        let output = self.helper(&["focus", app.as_str()], limit)?;
        Ok(output.stdout.trim() == "true")
    }

    /// Runs `sh -c <command>`. A failing exit status is `false`, a failed start an error.
    fn shell(&mut self, command: &ShellCommand, limit: Duration) -> Result<bool, Error> {
        // Answer with the command's success, and pass on a failed start
        match self.runner.run("sh", &["-c", command.as_str()], limit) {
            Ok(_) => Ok(true),
            Err(Error::Exit { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn screenshot(&mut self, path: &Path) -> Result<(), Error> {
        let path = path.to_string_lossy();
        self.runner
            .run("screencapture", &["-x", &path], SCREENSHOT_LIMIT)
            .map(drop)
    }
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

/// Parses `buttons` output.
fn parse_controls(text: &str) -> Option<Vec<Control>> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut fields = line.split('\t');
            let app = fields.next()?.to_owned();
            // Read the frontmost flag as a strict boolean
            let frontmost = match fields.next()? {
                "true" => true,
                "false" => false,
                _ => return None,
            };
            let label = fields.next()?.to_owned();
            let mut number = || fields.next().and_then(units::natural::<u32>);
            let (x, y, w, h) = (number()?, number()?, number()?, number()?);
            // Refuse a line with extra fields
            if fields.next().is_some() {
                return None;
            }
            let centre = Point {
                x: x.checked_add(w / 2)?,
                y: y.checked_add(h / 2)?,
            };
            Some(Control {
                app,
                frontmost,
                label,
                centre,
            })
        })
        .collect()
}

/// Parses `dock` output into names and icon centres.
fn parse_dock(text: &str) -> Option<Vec<(String, Point)>> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?;
            let mut number = || fields.next().and_then(units::natural::<u32>);
            let (x, y, w, h) = (number()?, number()?, number()?, number()?);
            // Refuse a line with extra fields
            if fields.next().is_some() {
                return None;
            }
            let centre = Point {
                x: x.checked_add(w / 2)?,
                y: y.checked_add(h / 2)?,
            };
            Some((name.to_owned(), centre))
        })
        .collect()
}

/// A window's frame from `x<TAB>y<TAB>width<TAB>height`, or `None` from an empty answer.
fn parse_window(output: String) -> Result<Option<Rect>, Error> {
    let line = output.trim_end();
    // Read an empty answer as a missing window
    if line.is_empty() {
        return Ok(None);
    }
    let fields: Vec<Option<u32>> = line.split('\t').map(units::natural::<u32>).collect();
    // Take exactly four numbers
    match fields.as_slice() {
        [Some(x), Some(y), Some(width), Some(height)] => Ok(Some(Rect {
            x: *x,
            y: *y,
            width: *width,
            height: *height,
        })),
        _ => Err(Error::UnexpectedOutput {
            what: "a window's frame",
            output,
        }),
    }
}

/// The keycaps macOS shows for `shortcut`: modifiers in the menus' order ⌃ ⌥ ⇧ ⌘, then the key.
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
    use crate::desktop::{Desktop, POLL_INTERVAL, UNTIL_POLL_INTERVAL};
    use crate::fixture::{
        ABSENT_BUTTON, ABSENT_WINDOW, APP, BUTTON, COMMAND, FAILSHOT, OTHER_APP, OTHER_WINDOW,
        OUTPUT, RAW_CAPTURE, STUCK_COMMAND, WINDOW,
    };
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

    // A window frame reads from one line of four whole numbers, and empty output means a missing window.
    #[test]
    fn a_window_frame_reads_from_one_line_or_none() {
        assert_eq!(
            parse_window("10\t20\t300\t200\n".into()),
            Ok(Some(Rect {
                x: 10,
                y: 20,
                width: 300,
                height: 200
            }))
        );
        assert_eq!(parse_window(String::new()), Ok(None));
        // Reject every frame line of the wrong shape
        for bad in [
            "10\t20\t300\n",
            "10\t20\t300\t200\t1\n",
            "a\tb\tc\td\n",
            "-1\t2\t3\t4\n",
        ] {
            assert!(parse_window(bad.into()).is_err(), "{bad:?}");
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

    /// Records every call and replies from a script of canned outputs.
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        replies: Vec<(&'static str, Result<Output, Error>)>,
        slept: Duration,
        /// Virtual time, advanced by `sleep` and by `run_cost` per `run`.
        clock: Duration,
        run_cost: Duration,
    }

    impl Fake {
        /// Queues a reply with `stdout` and `stderr` for the next call that starts with `prefix`.
        fn answer(mut self, prefix: &'static str, stdout: &str, stderr: &str) -> Self {
            let output = Output {
                stdout: stdout.into(),
                stderr: stderr.into(),
            };
            self.replies.push((prefix, Ok(output)));
            self
        }

        /// Queues a reply with `stdout` for the next call that starts with `prefix`.
        fn reply(self, prefix: &'static str, stdout: &str) -> Self {
            self.answer(prefix, stdout, "")
        }

        /// Queues a successful reply with `stderr` for the next call that starts with `prefix`.
        fn warn(self, prefix: &'static str, stderr: &str) -> Self {
            self.answer(prefix, "", stderr)
        }

        /// Queues an exit with `code` for the next call that starts with `prefix`.
        fn exit(mut self, prefix: &'static str, code: i32) -> Self {
            let error = Error::Exit {
                command: prefix.into(),
                code: Some(code),
                stderr: String::new(),
            };
            self.replies.push((prefix, Err(error)));
            self
        }
    }

    impl Runner for Fake {
        /// Records the call, charges its cost to the clock and hands back the matching reply.
        fn run(&mut self, program: &str, args: &[&str], limit: Duration) -> Result<Output, Error> {
            let line = command_line(program, args);
            self.calls.push(line.clone());
            // Time out a run that costs more than its limit
            if self.run_cost > limit {
                self.clock += limit;
                return Err(Error::TimedOut { command: line });
            }
            self.clock += self.run_cost;
            // Reply with the first canned output whose prefix matches, or with empty output
            match self
                .replies
                .iter()
                .position(|(prefix, _)| line.starts_with(prefix))
            {
                Some(i) => self.replies.remove(i).1,
                None => Ok(Output::default()),
            }
        }

        /// Advances the virtual clock without waiting.
        fn sleep(&mut self, duration: Duration) {
            self.slept += duration;
            self.clock += duration;
        }

        /// The virtual time spent so far.
        fn elapsed(&mut self) -> Duration {
            self.clock
        }
    }

    /// Steps built through the parser.
    fn steps(body: &str) -> Vec<Step> {
        tape::parse(&format!("version: 1\noutput: {OUTPUT}\nsteps:\n{body}"))
            .unwrap()
            .steps
    }

    /// Plays the steps of `body` on a desktop and hands back the runner.
    fn play(fake: Fake, body: &str) -> Result<Fake, Error> {
        let mut desktop = Desktop::new(Helper::new(fake));
        // Play each step in order and stop at the first failure
        for step in &steps(body) {
            desktop.play(step)?;
        }
        Ok(desktop.into_platform().into_runner())
    }

    /// The pointer moves among the recorded calls.
    fn moves(fake: &Fake) -> Vec<&str> {
        fake.calls
            .iter()
            .filter(|c| c.starts_with("taperec-desktop move "))
            .map(String::as_str)
            .collect()
    }

    /// The call that reads the pointer location.
    const POINTER: &str = "taperec-desktop pointer";
    /// The call that lists the Dock items.
    const DOCK: &str = "taperec-desktop dock";
    /// The call that lists the window titles.
    const WINDOWS: &str = "taperec-desktop windows";
    /// Dock geometry as reported on a macos-26 runner.
    const DOCK_ITEMS: &str = "Finder\t196\t986\t68\t84\nSystem Settings\t1420\t986\t68\t84\n\
                              Terminal\t1488\t986\t68\t84\nmissing value\t1556\t986\t30\t84\n";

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

    // A sleep step only waits its duration.
    #[test]
    fn sleep_waits() {
        let fake = play(Fake::default(), "  - sleep: 1.5s\n").unwrap();
        assert_eq!(fake.slept, Duration::from_millis(1500));
        assert_eq!(fake.calls, Vec::<String>::new());
    }

    // Typing hands the whole text and the typing speed to one helper run.
    #[test]
    fn types_the_text_in_one_run_at_typing_speed() {
        let fake = play(
            Fake::default(),
            "  - set: { typingSpeed: 80ms }\n  - type: \"hi!\"\n",
        )
        .unwrap();
        assert_eq!(fake.calls, ["taperec-desktop type hi! 80"]);
        // Expect the helper to keep the beat itself
        assert_eq!(fake.slept, Duration::ZERO);
    }

    // The run's limit grows with the time the keystrokes take.
    #[test]
    fn long_texts_fit_their_limit() {
        let fake = Fake {
            run_cost: ACTION_LIMIT + Duration::from_millis(160),
            ..Fake::default()
        };
        let typing = "  - set: { typingSpeed: 80ms }\n  - type: \"hi!\"\n";
        assert!(play(fake, typing).is_ok());
    }

    // An untypable character fails the step, naming the text and the helper's reason.
    #[test]
    fn untypable_characters_fail_the_step() {
        let mut fake = Fake::default();
        fake.replies.push((
            "taperec-desktop type café",
            Err(Error::Exit {
                command: "taperec-desktop type café 50".into(),
                code: Some(UNTYPABLE),
                stderr: "cannot type \"é\"\n".into(),
            }),
        ));
        let err = play(fake, "  - type: \"café\"\n").err();
        assert_eq!(
            err,
            Some(Error::Untypable {
                text: "café".into(),
                detail: "cannot type \"é\"".into(),
            })
        );
    }

    // Any other helper failure fails the step as it is.
    #[test]
    fn other_helper_failures_stay_failures() {
        let fake = Fake::default().exit("taperec-desktop type ab", 2);
        let err = play(fake, "  - type: \"ab\"\n").err();
        assert!(
            matches!(err, Some(Error::Exit { code: Some(2), .. })),
            "{err:?}"
        );
    }

    // Typing carries on past helper warnings.
    #[test]
    fn helper_warnings_keep_typing() {
        let fake = Fake::default().warn("taperec-desktop type ab", "some unrelated notice\n");
        assert!(play(fake, "  - type: \"ab\"\n").is_ok());
    }

    // Newline and tab reach the helper inside the text it types.
    #[test]
    fn types_newline_and_tab_as_keys() {
        let fake = play(Fake::default(), "  - type: \"a\\tb\\n\"\n").unwrap();
        assert_eq!(fake.calls, ["taperec-desktop type a\tb\n 50"]);
    }

    // Chords reach the helper as the tape writes them.
    #[test]
    fn presses_chords_as_tapes_write_them() {
        let fake = play(
            Fake::default(),
            "  - key: \"return\"\n  - key: \"cmd+space\"\n  - key: \"primary+shift+p\"\n",
        )
        .unwrap();
        assert_eq!(
            fake.calls,
            [
                "taperec-desktop key return",
                "taperec-desktop key cmd+space",
                "taperec-desktop key primary+shift+p",
            ]
        );
    }

    // The glide time includes the time the moves themselves take.
    #[test]
    fn glide_time_includes_the_moves_themselves() {
        let fake = Fake {
            run_cost: Duration::from_millis(10),
            ..Fake::default()
        }
        .reply(POINTER, "0\t0\n");
        let fake = play(
            fake,
            "  - set: { moveDuration: 500ms }\n  - moveTo: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();
        // Allow the pointer read, 500 ms of glide and the last move
        assert!(fake.clock <= Duration::from_millis(520), "{:?}", fake.clock);
        assert_eq!(moves(&fake).len(), 30);
    }

    // Slow moves skip points so the glide ends on time at its target.
    #[test]
    fn slow_moves_skip_points_to_keep_the_glide_on_time() {
        let fake = Fake {
            run_cost: Duration::from_millis(100),
            ..Fake::default()
        }
        .reply(POINTER, "0\t0\n");
        let fake = play(
            fake,
            "  - set: { moveDuration: 700ms }\n  - moveTo: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();
        // Allow the pointer read, the glide and one move that starts just before its time and runs past it
        assert!(
            fake.clock <= Duration::from_millis(1000),
            "{:?}",
            fake.clock
        );
        assert!(moves(&fake).len() <= 8, "{} moves", moves(&fake).len());
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 900 600"));
    }

    // A typed text costs the time of one helper run, which keeps the beat of its keystrokes.
    #[test]
    fn typing_costs_one_helper_run() {
        let fake = Fake {
            run_cost: Duration::from_millis(170),
            ..Fake::default()
        };
        let fake = play(fake, "  - set: { typingSpeed: 80ms }\n  - type: \"hi!\"\n").unwrap();
        // Expect the step to end when the one run ends
        assert_eq!(fake.clock, Duration::from_millis(170));
    }

    // A move glides at 60 Hz from the current pointer position to its target.
    #[test]
    fn move_glides_at_sixty_hz_from_current_position() {
        let fake = Fake::default().reply(POINTER, "100\t200\n");
        let fake = play(
            fake,
            "  - set: { moveDuration: 500ms }\n  - moveTo: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();
        let moves = moves(&fake);
        assert_eq!(moves.len(), 30);
        assert_eq!(moves.last(), Some(&"taperec-desktop move 900 600"));
        assert_eq!(fake.slept, Duration::from_millis(500));
    }

    // A click glides to its target and then clicks in place.
    #[test]
    fn click_glides_then_clicks_in_place() {
        let fake = Fake::default().reply(POINTER, "0\t0\n");
        let fake = play(fake, "  - click: { point: { x: 10, y: 20 } }\n").unwrap();
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 10 20"));
        assert_eq!(
            fake.calls.last().map(String::as_str),
            Some("taperec-desktop click")
        );
    }

    // A Dock target aims at the centre of its icon, names with spaces included.
    #[test]
    fn dock_targets_aim_at_the_icon_centre() {
        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(DOCK, DOCK_ITEMS);
        let fake = play(fake, "  - moveTo: { launcher: Terminal }\n").unwrap();
        // Aim at the icon centre, 1488 + 68/2 across and 986 + 84/2 down
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 1522 1028"));

        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(DOCK, DOCK_ITEMS);
        let fake = play(fake, "  - moveTo: { launcher: \"System Settings\" }\n").unwrap();
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 1454 1028"));
    }

    /// The call that lists the on-screen buttons.
    const CONTROLS: &str = "taperec-desktop buttons";
    /// The call that brings an app to the front.
    const FOCUS: &str = "taperec-desktop focus";
    /// The first-launch prompt as accessibility reported it on a macos-26-intel runner.
    const PROMPT: &str = "CoreServicesUIAgent\tfalse\tCancel\t845\t432\t112\t30\n\
                          CoreServicesUIAgent\tfalse\tOpen\t963\t432\t112\t30\n";

    // A button is clicked at its centre once it appears.
    #[test]
    fn buttons_are_clicked_at_their_centre_once_they_appear() {
        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(CONTROLS, "")
            .reply(CONTROLS, PROMPT);
        let fake = play(fake, "  - click: { button: \"Open\", timeout: 5s }\n").unwrap();
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 1019 447"));
        assert_eq!(
            fake.calls.last().map(String::as_str),
            Some("taperec-desktop click")
        );
        let polls = fake.calls.iter().filter(|c| *c == CONTROLS).count();
        assert_eq!(polls, 2);
    }

    // The frontmost app wins a label that several apps share.
    #[test]
    fn the_frontmost_app_wins_a_shared_label() {
        let controls = format!(
            "{OTHER_APP}\tfalse\t{BUTTON}\t0\t0\t10\t10\n{APP}\ttrue\t{BUTTON}\t100\t100\t10\t10\n"
        );
        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(CONTROLS, &controls);
        let fake = play(fake, &format!("  - moveTo: {{ button: \"{BUTTON}\" }}\n")).unwrap();
        assert_eq!(moves(&fake).last(), Some(&"taperec-desktop move 105 105"));
    }

    // A label in several background apps is ambiguous and names every app.
    #[test]
    fn a_label_in_several_background_apps_is_ambiguous() {
        let controls = format!(
            "{OTHER_APP}\tfalse\t{BUTTON}\t0\t0\t10\t10\n{APP}\tfalse\t{BUTTON}\t100\t100\t10\t10\n"
        );
        let fake = Fake::default().reply(CONTROLS, &controls);
        let err = play(fake, &format!("  - click: {{ button: \"{BUTTON}\" }}\n")).err();
        assert_eq!(
            err,
            Some(Error::AmbiguousControl {
                label: BUTTON.into(),
                apps: vec![APP.into(), OTHER_APP.into()],
            })
        );
    }

    // A button that never appears times out with its label.
    #[test]
    fn a_button_that_never_appears_times_out() {
        let fake = Fake::default().reply(CONTROLS, PROMPT);
        let err = play(
            fake,
            &format!("  - click: {{ button: \"{ABSENT_BUTTON}\", timeout: 1s }}\n"),
        )
        .err();
        assert_eq!(err, Some(Error::ControlNotFound(ABSENT_BUTTON.into())));
    }

    // A garbled button listing is an error.
    #[test]
    fn garbled_button_listing_is_an_error() {
        let fake =
            Fake::default().reply(CONTROLS, &format!("{APP}\tmaybe\t{BUTTON}\t1\t2\t3\t4\n"));
        let err = play(fake, &format!("  - click: {{ button: \"{BUTTON}\" }}\n")).err();
        assert!(
            matches!(
                err,
                Some(Error::UnexpectedOutput {
                    what: "on-screen buttons",
                    ..
                })
            ),
            "{err:?}"
        );
    }

    // A paste hands its text to the helper.
    #[test]
    fn paste_hands_the_text_to_the_helper() {
        let fake = play(Fake::default(), &format!("  - paste: \"{COMMAND}\"\n")).unwrap();
        assert_eq!(fake.calls, [format!("taperec-desktop paste {COMMAND}")]);
    }

    // A focus step waits until the app is in front.
    #[test]
    fn focus_waits_until_the_app_is_in_front() {
        let fake = Fake::default()
            .reply(FOCUS, "false\n")
            .reply(FOCUS, "true\n");
        let fake = play(fake, &format!("  - focus: \"{APP}\"\n")).unwrap();
        let focus = format!("taperec-desktop focus {APP}");
        assert_eq!(fake.calls, [focus.as_str(); 2]);
    }

    // A focus step fails when the app stays behind.
    #[test]
    fn focus_fails_when_the_app_stays_behind() {
        let err = play(Fake::default(), &format!("  - focus: \"{APP}\"\n")).err();
        assert_eq!(err, Some(Error::NotFrontmost(APP.into())));
    }

    // Button listings parse into labels, centres and frontmost flags.
    #[test]
    fn parses_button_listings() {
        let controls = parse_controls(PROMPT).unwrap();
        assert_eq!(controls.len(), 2);
        assert_eq!(controls[1].label, "Open");
        assert_eq!(controls[1].centre, Point { x: 1019, y: 447 });
        assert!(!controls[1].frontmost);
        assert_eq!(parse_controls(""), Some(vec![]));
        assert_eq!(parse_controls("a\ttrue\tb\t1\t2\t3"), None);
    }

    // A Dock target outside the Dock is an error.
    #[test]
    fn dock_targets_must_be_in_the_dock() {
        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(DOCK, DOCK_ITEMS);
        let err = play(fake, &format!("  - click: {{ launcher: {OTHER_APP} }}\n")).err();
        assert_eq!(err, Some(Error::NotALauncher(OTHER_APP.into())));
    }

    // A garbled Dock listing is an error.
    #[test]
    fn garbled_dock_listing_is_an_error() {
        let fake = Fake::default()
            .reply(POINTER, "0\t0\n")
            .reply(DOCK, &format!("{APP}\t1488\t986\n"));
        let err = play(fake, &format!("  - click: {{ launcher: {APP} }}\n")).err();
        assert!(
            matches!(
                err,
                Some(Error::UnexpectedOutput {
                    what: "Dock items",
                    ..
                })
            ),
            "{err:?}"
        );
    }

    /// Dock items from a macos-26 runner, with a trailing blank line.
    const RUNNER_DOCK: &str = "Finder\t196\t986\t68\t84\nApps\t264\t986\t68\t84\n\
        System Settings\t1420\t986\t68\t84\nTerminal\t1488\t986\t68\t84\n\
        missing value\t1556\t986\t30\t84\nDownloads\t1587\t986\t68\t84\nTrash\t1655\t986\t68\t84\n\n";

    // Dock listings parse across blank lines.
    #[test]
    fn parses_dock_listings_with_blank_lines() {
        let items = parse_dock(RUNNER_DOCK).unwrap();
        assert_eq!(items.len(), 7, "{items:?}");
        assert_eq!(
            items[3],
            ("Terminal".to_owned(), Point { x: 1522, y: 1028 })
        );
    }

    // Dock listings parse into names and icon centres, and malformed lines fail.
    #[test]
    fn parses_dock_listings() {
        let items = parse_dock(DOCK_ITEMS).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(
            items[2],
            ("Terminal".to_owned(), Point { x: 1522, y: 1028 })
        );
        assert_eq!(parse_dock(""), Some(vec![]));
        // Reject every dock line of the wrong shape
        for bad in [
            "a\t1\t2\t3",
            "a\t1\t2\t3\tx",
            "a\t-1\t2\t3\t4",
            "a\t+1\t2\t3\t4",
            "a\t1.5\t2\t3\t4",
        ] {
            assert_eq!(parse_dock(bad), None, "{bad:?}");
        }
    }

    // Waiting for a window polls until a title contains the text.
    #[test]
    fn wait_window_polls_until_a_title_contains_the_text() {
        let fake = Fake::default()
            .reply(WINDOWS, "Finder\n")
            .reply(WINDOWS, "Finder\n")
            .reply(WINDOWS, "Finder\nrunner — -bash — 80×24\n");
        let fake = play(fake, "  - waitWindow: { title: \"bash\" }\n").unwrap();
        assert_eq!(fake.calls, [WINDOWS; 3]);
        assert_eq!(fake.slept, POLL_INTERVAL * 2);
    }

    // Waiting for a window matches titles in any case.
    #[test]
    fn wait_window_ignores_case() {
        let fake = Fake::default().reply(WINDOWS, &format!("{OTHER_WINDOW}\n{WINDOW}\n"));
        let fake = play(fake, "  - waitWindow: { title: \"EXAMPLE app\" }\n").unwrap();
        assert_eq!(fake.calls, [WINDOWS]);
    }

    // A screenshot captures the screen silently.
    #[test]
    fn screenshot_captures_silently() {
        let mut desktop = Desktop::new(Helper::new(Fake::default()));
        desktop.screenshot(FAILSHOT).unwrap();
        assert_eq!(
            desktop.into_platform().into_runner().calls,
            [format!("screencapture -x {FAILSHOT}")]
        );
    }

    // Waiting for a window ends at its timeout.
    #[test]
    fn wait_window_respects_timeout() {
        let mut fake = Fake::default();
        // Keep the window absent on every poll
        for _ in 0..1000 {
            fake = fake.reply(WINDOWS, &format!("{OTHER_WINDOW}\n"));
        }
        let mut desktop = Desktop::new(Helper::new(fake));
        let err = steps(&format!(
            "  - waitWindow: {{ title: \"{ABSENT_WINDOW}\", timeout: 1s }}\n"
        ))
        .iter()
        .try_for_each(|s| desktop.play(s))
        .err();
        assert_eq!(err, Some(Error::WindowNotFound(ABSENT_WINDOW.into())));
        let fake = desktop.into_platform().into_runner();
        assert_eq!(fake.calls.len(), 11);
        assert_eq!(fake.slept, Duration::from_secs(1));
    }

    // Waiting for a window stops at a helper failure.
    #[test]
    fn wait_window_stops_on_helper_failure() {
        let fake = Fake::default().exit(WINDOWS, 1);
        let err = play(
            fake,
            &format!("  - waitWindow: {{ title: \"{WINDOW}\" }}\n"),
        )
        .err();
        assert!(
            matches!(err, Some(Error::Exit { code: Some(1), .. })),
            "{err:?}"
        );
    }

    // Waiting for a command runs the failure check after each failed attempt.
    #[test]
    fn wait_until_runs_the_failure_check_after_a_failed_attempt() {
        let fake = Fake::default()
            .exit("sh -c test -f ok", 1)
            .reply("sh -c test -f broken", "");
        let mut desktop = Desktop::new(Helper::new(fake));
        let err = steps("  - waitUntil: { command: test -f ok, failWhen: test -f broken }\n")
            .iter()
            .try_for_each(|s| desktop.play(s))
            .err();
        assert!(matches!(err, Some(Error::WaitFailed { .. })), "{err:?}");
        assert_eq!(
            desktop.into_platform().into_runner().calls,
            ["sh -c test -f ok", "sh -c test -f broken"]
        );
    }

    // Waiting for a command polls the shell until it succeeds.
    #[test]
    fn wait_until_polls_shell_until_success() {
        let fake = Fake::default()
            .exit("sh -c", 1)
            .exit("sh -c", 127)
            .reply("sh -c", "");
        let fake = play(
            fake,
            "  - waitUntil: { command: \"command -v code\", timeout: 1m }\n",
        )
        .unwrap();
        assert_eq!(fake.calls, ["sh -c command -v code"; 3]);
        assert_eq!(fake.slept, UNTIL_POLL_INTERVAL * 2);
    }

    // The wait timeout counts the time the command spends running.
    #[test]
    fn wait_until_timeout_counts_time_spent_running() {
        let mut fake = Fake {
            run_cost: Duration::from_secs(10),
            ..Fake::default()
        };
        // Fail the check on every run
        for _ in 0..1000 {
            fake = fake.exit("sh -c", 1);
        }
        let mut desktop = Desktop::new(Helper::new(fake));
        let err = steps("  - waitUntil: { command: \"slow-check\", timeout: 1m }\n")
            .iter()
            .try_for_each(|s| desktop.play(s))
            .err();
        assert_eq!(err, Some(Error::ConditionNotMet("slow-check".into())));
        let fake = desktop.into_platform().into_runner();
        // Expect the end within one run and one poll interval of the deadline
        assert!(
            fake.clock <= Duration::from_secs(70) + UNTIL_POLL_INTERVAL,
            "{:?}",
            fake.clock
        );
        assert!(fake.calls.len() <= 7, "{} runs", fake.calls.len());
    }

    // A hanging attempt ends at the wait deadline.
    #[test]
    fn wait_until_ends_a_hanging_attempt_at_the_deadline() {
        let fake = Fake {
            run_cost: Duration::from_secs(600),
            ..Fake::default()
        };
        let mut desktop = Desktop::new(Helper::new(fake));
        let err = steps(&format!(
            "  - waitUntil: {{ command: \"{STUCK_COMMAND}\", timeout: 1m }}\n"
        ))
        .iter()
        .try_for_each(|s| desktop.play(s))
        .err();
        assert_eq!(err, Some(Error::ConditionNotMet(STUCK_COMMAND.into())));
        assert_eq!(
            desktop.into_platform().into_runner().clock,
            Duration::from_secs(60)
        );
    }

    // A stuck key ends the tape at the action limit.
    #[test]
    fn a_stuck_key_ends_the_tape_at_the_action_limit() {
        let fake = Fake {
            run_cost: Duration::from_secs(600),
            ..Fake::default()
        };
        let mut desktop = Desktop::new(Helper::new(fake));
        let err = steps("  - key: return\n")
            .iter()
            .try_for_each(|s| desktop.play(s))
            .err();
        assert_eq!(
            err,
            Some(Error::TimedOut {
                command: "taperec-desktop key return".into()
            })
        );
        assert_eq!(desktop.into_platform().into_runner().clock, ACTION_LIMIT);
    }

    /// An `alive` check that turns false on its `n`th call.
    fn alive_for(n: usize) -> impl FnMut() -> bool {
        let mut calls = 0;
        move || {
            calls += 1;
            calls < n
        }
    }

    // A wait ends when the recording stops.
    #[test]
    fn waits_end_when_the_recording_stops() {
        let mut fake = Fake::default();
        // Fail the check on every run
        for _ in 0..1000 {
            fake = fake.exit("sh -c", 1);
        }
        let mut desktop = Desktop::new(Helper::new(fake));
        let step = &steps("  - waitUntil: { command: \"false\", timeout: 30m }\n")[0];
        assert_eq!(
            desktop.play_while(step, &mut alive_for(3)),
            Err(Error::Interrupted)
        );
        assert!(desktop.into_platform().into_runner().calls.len() <= 3);
    }

    // A sleep ends when the recording stops.
    #[test]
    fn sleeps_end_when_the_recording_stops() {
        let mut desktop = Desktop::new(Helper::new(Fake::default()));
        let step = &steps("  - sleep: 5m\n")[0];
        assert_eq!(
            desktop.play_while(step, &mut alive_for(3)),
            Err(Error::Interrupted)
        );
        assert!(desktop.into_platform().into_runner().slept <= Duration::from_secs(3));
    }

    // Waiting for a command that keeps failing ends at its timeout.
    #[test]
    fn wait_until_times_out() {
        let mut fake = Fake::default();
        // Fail the check on every run
        for _ in 0..1000 {
            fake = fake.exit("sh -c", 1);
        }
        let err = play(fake, "  - waitUntil: { command: \"false\", timeout: 2s }\n").err();
        assert_eq!(err, Some(Error::ConditionNotMet("false".into())));
    }

    // Warp markers leave the desktop untouched.
    #[test]
    fn warp_markers_touch_nothing() {
        let fake = play(
            Fake::default(),
            "  - warp:\n      length: 1s\n      steps: []\n",
        )
        .unwrap();
        assert_eq!(fake.calls, Vec::<String>::new());
        assert_eq!(fake.slept, Duration::ZERO);
    }

    // A garbled pointer location is an error.
    #[test]
    fn garbled_pointer_location_is_an_error() {
        // Reject every pointer location of the wrong shape
        for output in ["huh\n", "1\t2\t3\n", "-5\t7\n", "+5\t7\n", "5,7\n"] {
            let fake = Fake::default().reply(POINTER, output);
            let err = play(fake, "  - moveTo: { point: { x: 1, y: 1 } }\n").err();
            assert!(
                matches!(
                    err,
                    Some(Error::UnexpectedOutput {
                        what: "pointer location",
                        ..
                    })
                ),
                "{output:?}: {err:?}"
            );
        }
    }
}
