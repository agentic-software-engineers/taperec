//! The contract every desktop implementation keeps, written once against [`Platform`] and [`Recorder`] and run
//! against each one: a simulated desktop in the unit tests, and each OS's own on its runners.
//!
//! The contract drives a fixture app: a window titled [`FIXTURE_WINDOW`] with the buttons `Cancel` and `Open`
//! and a text field. A [`Witness`] reports what reached the fixture, so each contract checks the effect of a
//! capability, not only that the call returned.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use super::{Control, Error, Platform, Recorder, Window};
use crate::tape::{self, AppName, Point, Rect};

/// The fixture window's title.
pub const FIXTURE_WINDOW: &str = "taperec fixture";
/// The label of the fixture's button the contract presses.
pub const FIXTURE_BUTTON: &str = "Open";
/// The label of a button on the cover app's open panel.
pub const PANEL_BUTTON: &str = "Cancel";
/// A point near the screen's top-left corner, inside the cover app's window and beside its panel.
const CORNER: Point = Point { x: 10, y: 100 };
/// How long a contract waits for an effect to show.
const PATIENCE: Duration = Duration::from_secs(10);
/// How often a contract looks again for an effect.
const LOOK_AGAIN: Duration = Duration::from_millis(250);
/// The pace between typed keystrokes.
const TYPING: Duration = Duration::from_millis(30);

/// What reached the fixture, as the fixture of one OS reports it.
pub trait Witness {
    /// The fixture's app name, e.g. `taperec-fixture`.
    fn fixture_app(&self) -> &'static str;

    /// An app other than the fixture, which focus brings forward and back.
    fn other_app(&self) -> &'static str;

    /// The cover app's name: an app whose window spans the screen, with an open panel on it.
    fn cover_app(&self) -> &'static str;

    /// Starts the cover app when `shown`, returning once its panel answers, and quits it otherwise.
    fn cover(&mut self, shown: bool);

    /// A launcher every desktop of the OS shows, e.g. `Finder` on macOS.
    fn standard_launcher(&self) -> &'static str;

    /// The lines the fixture logged so far: `pressed <button>`, `entered <text>`, `chord <modifiers> <key>`.
    fn log(&mut self) -> Vec<String>;

    /// When the recording at `path` starts on the recorder's clock, and how long it runs, once it reads as a
    /// whole video.
    fn video(&mut self, path: &Path) -> Option<(Duration, Duration)>;
}

/// A broken contract, with what the implementation did instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken(pub String);

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Error> for Broken {
    fn from(error: Error) -> Self {
        Self(error.to_string())
    }
}

/// One contract's outcome.
type Kept = Result<(), Broken>;

/// Every platform contract by name, each run against `platform` and `witness`. Each contract sets up the
/// state it needs, and the ones that aim at the fixture control take its centre from the buttons contract.
pub fn platform_contracts<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
) -> Vec<(&'static str, Kept)> {
    let mut outcomes: Vec<(&'static str, Kept)> = Vec::new();
    outcomes.push((
        "windows list the fixture",
        windows_list_the_fixture(platform),
    ));
    let open = buttons_find_the_fixture_control(platform, witness);
    outcomes.push(("buttons find the fixture control", open.clone().map(|_| ())));
    // Run the contracts that aim at the control once it is found
    if let Ok(open) = open {
        outcomes.push((
            "the pointer lands where moved",
            pointer_lands_where_moved(platform, open),
        ));
        outcomes.push((
            "a click presses the control under the pointer",
            click_presses_the_control_under_the_pointer(platform, witness, open),
        ));
        outcomes.push((
            "window_at frames the control",
            window_at_frames_the_control(platform, witness, open),
        ));
        outcomes.push((
            "window_at names the app whose window covers",
            window_at_names_the_covering_app(platform, witness, open),
        ));
    }
    outcomes.push((
        "focus brings apps forward",
        focus_brings_apps_forward(platform, witness),
    ));
    outcomes.push(("typed text arrives", typed_text_arrives(platform, witness)));
    outcomes.push((
        "pasted text arrives whole",
        paste_arrives_whole(platform, witness),
    ));
    outcomes.push((
        "chords arrive with their modifiers",
        chords_arrive_with_their_modifiers(platform, witness),
    ));
    outcomes.push((
        "launchers list the standard one",
        launchers_list_the_standard_one(platform, witness),
    ));
    outcomes.push((
        "untypable text types nothing",
        untypable_text_types_nothing(platform, witness),
    ));
    outcomes
}

/// Every recorder contract, by name: a recording that runs and stops, and one aborted partway.
pub fn recorder_contracts<P: Platform, R: Recorder, W: Witness>(
    platform: &mut P,
    recorder: &mut R,
    witness: &mut W,
    dir: &Path,
) -> Vec<(&'static str, Kept)> {
    // Name each recording with the file type the recorder writes
    let extension = recorder.raw_extension();
    vec![
        (
            "a recording stamps its start and lasts while it runs",
            recording_stamps_its_start(
                platform,
                recorder,
                witness,
                &dir.join(format!("record.{extension}")),
            ),
        ),
        (
            "an aborted recording stays readable",
            an_aborted_recording_stays_readable(
                platform,
                recorder,
                witness,
                &dir.join(format!("aborted.{extension}")),
            ),
        ),
    ]
}

/// The 100 characters the text contracts send: every printable ASCII character, then some beyond the keyboard.
#[must_use]
pub fn test_line() -> String {
    (32_u8..=126)
        .map(char::from)
        .chain("éüß€x".chars())
        .collect()
}

/// Waits up to [`PATIENCE`] for `check` to hold on the platform's own clock, looking again every [`LOOK_AGAIN`].
fn eventually<P: Platform>(platform: &mut P, mut check: impl FnMut(&mut P) -> bool) -> bool {
    let deadline = platform.elapsed() + PATIENCE;
    // Look until the check holds or time runs out
    loop {
        // Stop as soon as the effect shows
        if check(platform) {
            return true;
        }
        // Give up at the deadline
        if platform.elapsed() >= deadline {
            return false;
        }
        platform.sleep(LOOK_AGAIN);
    }
}

fn windows_list_the_fixture<P: Platform>(platform: &mut P) -> Kept {
    let listed = eventually(platform, |p| {
        p.windows(PATIENCE)
            .is_ok_and(|titles| titles.iter().any(|title| title == FIXTURE_WINDOW))
    });
    listed.then_some(()).ok_or_else(|| {
        Broken(format!(
            "no window titled {FIXTURE_WINDOW}: {:?}",
            platform.windows(PATIENCE)
        ))
    })
}

fn buttons_find_the_fixture_control<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &W,
) -> Result<Point, Broken> {
    forward(platform, witness.fixture_app())?;
    let buttons = platform.buttons(PATIENCE)?;
    let open: Vec<&Control> = buttons
        .iter()
        .filter(|b| b.label == FIXTURE_BUTTON)
        .collect();
    // Require exactly one such button, in the frontmost fixture
    match open.as_slice() {
        [control] if control.app == witness.fixture_app() && control.frontmost => {
            Ok(control.centre)
        }
        _ => Err(Broken(format!("{FIXTURE_BUTTON} buttons: {open:?}"))),
    }
}

fn pointer_lands_where_moved<P: Platform>(platform: &mut P, at: Point) -> Kept {
    platform.move_to(at)?;
    let pointer = platform.pointer()?;
    (pointer == at)
        .then_some(())
        .ok_or_else(|| Broken(format!("moved to {at:?}, the pointer is at {pointer:?}")))
}

fn click_presses_the_control_under_the_pointer<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
    at: Point,
) -> Kept {
    forward(platform, witness.fixture_app())?;
    platform.move_to(at)?;
    platform.click()?;
    let pressed = format!("pressed {FIXTURE_BUTTON}");
    eventually(platform, |_| witness.log().contains(&pressed))
        .then_some(())
        .ok_or_else(|| {
            Broken(format!(
                "the click missed {FIXTURE_BUTTON}: {:?}",
                witness.log()
            ))
        })
}

fn window_at_frames_the_control<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &W,
    at: Point,
) -> Kept {
    let Some(Window { app, frame }) = platform.window_at(at)? else {
        return Err(Broken(format!("no window under {at:?}")));
    };
    // Name the app that owns the window instead of the fixture
    if app != witness.fixture_app() {
        return Err(Broken(format!("the window under {at:?} belongs to {app}")));
    }
    let holds = frame.x <= at.x
        && frame.y <= at.y
        && frame.x + frame.width > at.x
        && frame.y + frame.height > at.y;
    holds
        .then_some(())
        .ok_or_else(|| Broken(format!("the window {frame:?} misses {at:?}")))
}

fn window_at_names_the_covering_app<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
    open: Point,
) -> Kept {
    forward(platform, witness.fixture_app())?;
    let fixture = platform.window_at(open)?.map(|w| w.frame);
    witness.cover(true);
    let named = covering_app_named(platform, witness, open, fixture);
    witness.cover(false);
    forward(platform, witness.fixture_app())?;
    named
}

/// Checks, with the cover app in front, that `window_at` names it over the fixture's control and over a button of
/// its own open panel, and frames the fixture's window apart from the screen the cover spans.
fn covering_app_named<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &W,
    open: Point,
    fixture: Option<Rect>,
) -> Kept {
    let cover = witness.cover_app();
    forward(platform, cover)?;
    let owner = |p: &mut P, at: Point| p.window_at(at).ok().flatten().map(|w| w.app);
    // Name the app the covered control reads as
    if !eventually(platform, |p| owner(p, open).as_deref() == Some(cover)) {
        let read = owner(platform, open);
        return Err(Broken(format!(
            "the window over the fixture's {FIXTURE_BUTTON} reads as {read:?}, not {cover}"
        )));
    }
    let spanned = platform.window_at(CORNER)?.map(|w| w.frame);
    // Name the frames when the fixture's window reads as wide as the screen
    if let (Some(fixture), Some(screen)) = (fixture, spanned) {
        // Report a fixture window as wide as the screen the cover spans
        if fixture.width >= screen.width {
            return Err(Broken(format!(
                "the fixture's window {fixture:?} reads as wide as the screen {screen:?}"
            )));
        }
    }
    let mut panel = None;
    let shown = eventually(platform, |p| {
        panel = p
            .buttons(PATIENCE)
            .unwrap_or_default()
            .into_iter()
            .find(|b| b.app == cover && b.label == PANEL_BUTTON);
        panel.is_some()
    });
    let Some(centre) = panel.filter(|_| shown).map(|b| b.centre) else {
        return Err(Broken(format!(
            "no {PANEL_BUTTON} button on the {cover} panel"
        )));
    };
    let read = owner(platform, centre);
    (read.as_deref() == Some(cover))
        .then_some(())
        .ok_or_else(|| {
            Broken(format!(
                "the window under the {cover} panel's {PANEL_BUTTON} reads as {read:?}"
            ))
        })
}

fn focus_brings_apps_forward<P: Platform, W: Witness>(platform: &mut P, witness: &W) -> Kept {
    forward(platform, witness.other_app())?;
    forward(platform, witness.fixture_app())
}

/// Brings `app` to the front and waits until the platform reports it there, naming it when it stays behind.
fn forward<P: Platform>(platform: &mut P, app: &str) -> Kept {
    let name = AppName::named(app);
    eventually(platform, |p| p.focus(&name, PATIENCE).unwrap_or(false))
        .then_some(())
        .ok_or_else(|| Broken(format!("{app} stayed behind")))
}

/// Sends `text` and Return through `send`, then reads back the line the fixture entered.
fn entered<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
    send: impl FnOnce(&mut P) -> Result<(), Error>,
) -> Result<String, Broken> {
    forward(platform, witness.fixture_app())?;
    let before = entries(witness).len();
    send(platform)?;
    platform.key(&chord("return")?)?;
    // Wait for the fixture to log the entered line
    if !eventually(platform, |_| entries(witness).len() > before) {
        return Err(Broken("Return never arrived".into()));
    }
    entries(witness)
        .pop()
        .ok_or_else(|| Broken("the fixture logged no line".into()))
}

/// The lines the fixture entered so far.
fn entries<W: Witness>(witness: &mut W) -> Vec<String> {
    witness
        .log()
        .into_iter()
        .filter_map(|line| line.strip_prefix("entered ").map(str::to_owned))
        .collect()
}

fn typed_text_arrives<P: Platform, W: Witness>(platform: &mut P, witness: &mut W) -> Kept {
    let line = test_line();
    let typed = entered(platform, witness, |p| p.type_text(&line, TYPING))?;
    // Allow for the rare synthetic keystroke an OS drops
    if typed == line || dropped_one(&typed, &line) {
        Ok(())
    } else {
        Err(Broken(format!("typed: {typed}")))
    }
}

/// Whether `got` is `line` with exactly one character missing.
fn dropped_one(got: &str, line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    (0..chars.len()).any(|skip| {
        let kept: String = chars
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, c)| c)
            .collect();
        kept == got
    })
}

fn paste_arrives_whole<P: Platform, W: Witness>(platform: &mut P, witness: &mut W) -> Kept {
    let line = test_line();
    let pasted = entered(platform, witness, |p| p.paste(&line))?;
    (pasted == line)
        .then_some(())
        .ok_or_else(|| Broken(format!("pasted: {pasted}")))
}

fn chords_arrive_with_their_modifiers<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
) -> Kept {
    forward(platform, witness.fixture_app())?;
    // Press each chord and compare the modifiers that arrive, named as tapes name them
    for (written, held) in [
        ("ctrl+`", &["ctrl"][..]),
        ("primary+shift+p", &["primary", "shift"][..]),
        ("primary+k", &["primary"][..]),
        ("ctrl+alt+arrow-left", &["alt", "ctrl"][..]),
    ] {
        let before = chords(witness).len();
        platform.key(&chord(written)?)?;
        // Name the chord once the wait for it runs out
        if !eventually(platform, |_| chords(witness).len() > before) {
            return Err(Broken(format!("{written} never arrived")));
        }
        let arrived = chords(witness).pop().unwrap_or_default();
        let expected: BTreeSet<String> = held.iter().map(|m| (*m).to_owned()).collect();
        // Name the chord that arrived with other modifiers
        if arrived != expected {
            return Err(Broken(format!("{written} arrived holding {arrived:?}")));
        }
    }
    Ok(())
}

/// The modifiers of each chord the fixture logged so far.
fn chords<W: Witness>(witness: &mut W) -> Vec<BTreeSet<String>> {
    witness
        .log()
        .iter()
        .filter_map(|line| line.strip_prefix("chord "))
        .map(|rest| {
            rest.split(' ')
                .next()
                .unwrap_or_default()
                .split('+')
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

fn launchers_list_the_standard_one<P: Platform, W: Witness>(platform: &mut P, witness: &W) -> Kept {
    let launchers = platform.launchers()?;
    launchers
        .iter()
        .any(|(name, _)| name == witness.standard_launcher())
        .then_some(())
        .ok_or_else(|| {
            Broken(format!(
                "no {} among {launchers:?}",
                witness.standard_launcher()
            ))
        })
}

fn untypable_text_types_nothing<P: Platform, W: Witness>(
    platform: &mut P,
    witness: &mut W,
) -> Kept {
    let before = witness.log();
    // Expect the bell character, outside every keyboard, to be refused whole
    match platform.type_text("\u{7}", TYPING) {
        Err(Error::Untypable { .. }) if witness.log() == before => Ok(()),
        other => Err(Broken(format!("typing a bell gave {other:?}"))),
    }
}

fn recording_stamps_its_start<P: Platform, R: Recorder, W: Witness>(
    platform: &mut P,
    recorder: &mut R,
    witness: &mut W,
    path: &Path,
) -> Kept {
    let before = recorder.clock();
    recorder.start(path).map_err(|e| Broken(e.to_string()))?;
    // Move the pointer meanwhile, so the screen changes while it records
    for step in 0..5_u32 {
        platform.move_to(Point {
            x: 300 + step * 200,
            y: 400,
        })?;
        platform.sleep(Duration::from_millis(1300));
        recorder.check().map_err(|e| Broken(e.to_string()))?;
    }
    recorder.stop().map_err(|e| Broken(e.to_string()))?;
    let after = recorder.clock();
    let Some((start, length)) = witness.video(path) else {
        return Err(Broken(format!("{} reads as no video", path.display())));
    };
    let ran = after.saturating_sub(before);
    // Stamp the first frame between start and stop, and keep nearly the whole time recorded
    if start < before || start > after {
        Err(Broken(format!(
            "the recording starts at {start:?}, outside {before:?}..{after:?}"
        )))
    } else if length + Duration::from_millis(600) < ran.min(Duration::from_millis(6500)) {
        Err(Broken(format!("the recording lasts {length:?} of {ran:?}")))
    } else {
        Ok(())
    }
}

fn an_aborted_recording_stays_readable<P: Platform, R: Recorder, W: Witness>(
    platform: &mut P,
    recorder: &mut R,
    witness: &mut W,
    path: &Path,
) -> Kept {
    recorder.start(path).map_err(|e| Broken(e.to_string()))?;
    platform.sleep(Duration::from_secs(4));
    recorder.abort();
    // Accept the partial recording once it reads as a video of some length
    match witness.video(path) {
        Some((_, length)) if length >= Duration::from_secs(2) => Ok(()),
        other => Err(Broken(format!("the aborted recording reads as {other:?}"))),
    }
}

/// The chord written as `value`, which every contract writes correctly.
fn chord(value: &str) -> Result<tape::KeyChord, Broken> {
    tape::chord(value).ok_or_else(|| Broken(format!("{value} is no chord")))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;
    use crate::platform::{CaptureError, Shortcut};
    use crate::tape::{Key, KeyChord, Modifier, Rect, ShellCommand};

    /// The fixture's log, shared by the simulated desktop and its witness.
    type Log = Rc<RefCell<Vec<String>>>;

    /// The fixture's window, with Open inside it.
    const WINDOW: Rect = Rect {
        x: 720,
        y: 460,
        width: 480,
        height: 160,
    };
    const OPEN: Point = Point { x: 1125, y: 576 };
    /// The cover app's window, spanning the screen, and its panel's button.
    const COVER: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const PANEL: Point = Point { x: 960, y: 700 };

    /// A desktop that behaves as the contract expects: the fixture window, a text field and an app to switch to.
    struct Simulated {
        log: Log,
        covered: Rc<Cell<bool>>,
        pointer: Point,
        field: String,
        clipboard: String,
        clock: Duration,
    }

    impl Platform for Simulated {
        fn sleep(&mut self, duration: Duration) {
            self.clock += duration;
        }

        fn elapsed(&mut self) -> Duration {
            self.clock
        }

        fn pointer(&mut self) -> Result<Point, Error> {
            Ok(self.pointer)
        }

        fn move_to(&mut self, point: Point) -> Result<(), Error> {
            self.pointer = point;
            Ok(())
        }

        fn click(&mut self) -> Result<(), Error> {
            // Press Open when the pointer rests on it
            if self.pointer == OPEN {
                self.log
                    .borrow_mut()
                    .push(format!("pressed {FIXTURE_BUTTON}"));
            }
            Ok(())
        }

        fn key(&mut self, chord: &KeyChord) -> Result<(), Error> {
            // Enter the field on Return, and log every chord with a modifier
            if chord.modifiers().is_empty() {
                let line = std::mem::take(&mut self.field);
                self.log.borrow_mut().push(format!("entered {line}"));
            } else {
                let mut held: Vec<&str> = chord
                    .modifiers()
                    .iter()
                    // Name each modifier as tapes write it
                    .map(|m| match m {
                        Modifier::Primary | Modifier::Meta => "primary",
                        Modifier::Ctrl => "ctrl",
                        Modifier::Alt => "alt",
                        Modifier::Shift => "shift",
                    })
                    .collect();
                held.sort_unstable();
                // Write the key as a character or by its name
                let key = match chord.key() {
                    Key::Char(c) => c.to_string(),
                    Key::Named(name) => (*name).to_owned(),
                };
                self.log
                    .borrow_mut()
                    .push(format!("chord {} {key}", held.join("+")));
            }
            Ok(())
        }

        fn shortcut_labels(&self, _: Shortcut<'_>) -> Vec<String> {
            Vec::new()
        }

        fn type_text(&mut self, text: &str, _: Duration) -> Result<(), Error> {
            // Refuse text with a control character whole, as keyboards type printable characters only
            if let Some(c) = text.chars().find(|c| c.is_control()) {
                return Err(Error::Untypable {
                    text: text.into(),
                    detail: format!("cannot type {c:?}"),
                });
            }
            self.field.push_str(text);
            Ok(())
        }

        fn paste(&mut self, text: &str) -> Result<(), Error> {
            self.clipboard = text.into();
            self.field.push_str(&self.clipboard);
            Ok(())
        }

        fn window_at(&mut self, at: Point) -> Result<Option<Window>, Error> {
            // Answer with the cover's window while the cover runs
            if self.covered.get() {
                return Ok(Some(Window {
                    app: "cover".into(),
                    frame: COVER,
                }));
            }
            let inside = (WINDOW.x..WINDOW.x + WINDOW.width).contains(&at.x)
                && (WINDOW.y..WINDOW.y + WINDOW.height).contains(&at.y);
            Ok(inside.then(|| Window {
                app: "fixture".into(),
                frame: WINDOW,
            }))
        }

        fn windows(&mut self, _: Duration) -> Result<Vec<String>, Error> {
            Ok(vec![FIXTURE_WINDOW.into()])
        }

        fn buttons(&mut self, _: Duration) -> Result<Vec<Control>, Error> {
            let mut buttons = vec![Control {
                app: "fixture".into(),
                frontmost: !self.covered.get(),
                label: FIXTURE_BUTTON.into(),
                centre: OPEN,
            }];
            // Show the cover's panel while the cover runs
            if self.covered.get() {
                buttons.push(Control {
                    app: "cover".into(),
                    frontmost: true,
                    label: PANEL_BUTTON.into(),
                    centre: PANEL,
                });
            }
            Ok(buttons)
        }

        fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
            Ok(vec![("Files".into(), Point { x: 100, y: 1040 })])
        }

        fn focus(&mut self, _: &AppName, _: Duration) -> Result<bool, Error> {
            Ok(true)
        }

        fn shell(&mut self, _: &ShellCommand, _: Duration) -> Result<bool, Error> {
            Ok(true)
        }

        fn screenshot(&mut self, _: &Path) -> Result<(), Error> {
            Ok(())
        }
    }

    /// A recorder on the simulated desktop's clock, keeping each video's start and length.
    struct SimulatedRecorder {
        clock: Rc<RefCell<Duration>>,
        recording: Option<(std::path::PathBuf, Duration)>,
        videos: Rc<RefCell<Vec<(std::path::PathBuf, Duration, Duration)>>>,
    }

    impl SimulatedRecorder {
        fn finish(&mut self) {
            // Keep the video that was recording
            if let Some((path, start)) = self.recording.take() {
                let now = *self.clock.borrow();
                self.videos
                    .borrow_mut()
                    .push((path, start, now.saturating_sub(start)));
            }
        }
    }

    impl Recorder for SimulatedRecorder {
        fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
            self.recording = Some((out.to_owned(), *self.clock.borrow()));
            Ok(())
        }

        fn check(&mut self) -> Result<(), CaptureError> {
            Ok(())
        }

        fn stop(&mut self) -> Result<(), CaptureError> {
            self.finish();
            Ok(())
        }

        fn abort(&mut self) {
            self.finish();
        }

        fn clock(&self) -> Duration {
            *self.clock.borrow()
        }

        fn raw_extension(&self) -> &'static str {
            "mov"
        }
    }

    struct SimulatedWitness {
        log: Log,
        covered: Rc<Cell<bool>>,
        videos: Rc<RefCell<Vec<(std::path::PathBuf, Duration, Duration)>>>,
    }

    impl Witness for SimulatedWitness {
        fn fixture_app(&self) -> &'static str {
            "fixture"
        }

        fn other_app(&self) -> &'static str {
            "Notes"
        }

        fn cover_app(&self) -> &'static str {
            "cover"
        }

        fn cover(&mut self, shown: bool) {
            self.covered.set(shown);
        }

        fn standard_launcher(&self) -> &'static str {
            "Files"
        }

        fn log(&mut self) -> Vec<String> {
            self.log.borrow().clone()
        }

        fn video(&mut self, path: &Path) -> Option<(Duration, Duration)> {
            self.videos
                .borrow()
                .iter()
                .find(|(p, _, _)| p == path)
                .map(|(_, start, length)| (*start, *length))
        }
    }

    // A desktop that behaves as expected keeps every platform contract.
    #[test]
    fn a_faithful_desktop_keeps_every_platform_contract() {
        let log = Log::default();
        let videos = Rc::default();
        let covered = Rc::new(Cell::new(false));
        let mut desktop = Simulated {
            log: Rc::clone(&log),
            covered: Rc::clone(&covered),
            pointer: Point { x: 0, y: 0 },
            field: String::new(),
            clipboard: String::new(),
            clock: Duration::ZERO,
        };
        let mut witness = SimulatedWitness {
            log,
            covered,
            videos,
        };

        let outcomes = platform_contracts(&mut desktop, &mut witness);

        assert_eq!(outcomes.len(), 12, "{outcomes:?}");
        let broken: Vec<_> = outcomes.iter().filter(|(_, kept)| kept.is_err()).collect();
        assert_eq!(broken, Vec::<&(&str, Kept)>::new());
    }

    // A click beside the control breaks the click contract.
    #[test]
    fn a_lost_click_breaks_its_contract() {
        let log = Log::default();
        let videos = Rc::default();
        let covered = Rc::new(Cell::new(false));
        let mut desktop = Simulated {
            log: Rc::clone(&log),
            covered: Rc::clone(&covered),
            pointer: Point { x: 0, y: 0 },
            field: String::new(),
            clipboard: String::new(),
            clock: Duration::ZERO,
        };
        let mut witness = SimulatedWitness {
            log,
            covered,
            videos,
        };
        // Click beside Open
        let beside = Point { x: 1, y: 1 };

        let click = click_presses_the_control_under_the_pointer(&mut desktop, &mut witness, beside);

        assert!(click.is_err(), "{click:?}");
    }

    // A recorder on the desktop's clock keeps every recorder contract.
    #[test]
    fn a_faithful_recorder_keeps_every_recorder_contract() {
        let log = Log::default();
        let videos: Rc<RefCell<Vec<(std::path::PathBuf, Duration, Duration)>>> = Rc::default();
        let clock = Rc::new(RefCell::new(Duration::ZERO));
        let covered = Rc::new(Cell::new(false));
        let mut desktop = Simulated {
            log: Rc::clone(&log),
            covered: Rc::clone(&covered),
            pointer: Point { x: 0, y: 0 },
            field: String::new(),
            clipboard: String::new(),
            clock: Duration::ZERO,
        };
        let mut recorder = SimulatedRecorder {
            clock: Rc::clone(&clock),
            recording: None,
            videos: Rc::clone(&videos),
        };
        let mut witness = SimulatedWitness {
            log,
            covered,
            videos,
        };
        // Let the recorder read the desktop's clock through a desktop that keeps both in step
        let mut synced = Synced {
            desktop: &mut desktop,
            clock: &clock,
        };

        let outcomes =
            recorder_contracts(&mut synced, &mut recorder, &mut witness, Path::new("/v"));

        let broken: Vec<_> = outcomes.iter().filter(|(_, kept)| kept.is_err()).collect();
        assert_eq!(broken, Vec::<&(&str, Kept)>::new());
    }

    // Text short by one character counts as arrived.
    #[test]
    fn text_short_by_one_character_counts_as_arrived() {
        let arrived = dropped_one("ac", "abc");

        assert!(arrived);
    }

    // Text short by two characters counts as lost.
    #[test]
    fn text_short_by_two_characters_counts_as_lost() {
        let arrived = dropped_one("a", "abc");

        assert!(!arrived);
    }

    // Whole text counts as whole rather than as a dropped keystroke.
    #[test]
    fn whole_text_counts_as_whole_rather_than_dropped() {
        let dropped = dropped_one("abc", "abc");

        assert!(!dropped);
    }

    // The test line holds 100 characters.
    #[test]
    fn the_test_line_holds_100_characters() {
        let line = test_line();

        assert_eq!(line.chars().count(), 100);
    }

    /// The simulated desktop with the recorder's clock kept in step with its own.
    struct Synced<'a> {
        desktop: &'a mut Simulated,
        clock: &'a Rc<RefCell<Duration>>,
    }

    impl Platform for Synced<'_> {
        fn sleep(&mut self, duration: Duration) {
            self.desktop.sleep(duration);
            *self.clock.borrow_mut() = self.desktop.clock;
        }

        fn elapsed(&mut self) -> Duration {
            self.desktop.elapsed()
        }

        fn pointer(&mut self) -> Result<Point, Error> {
            self.desktop.pointer()
        }

        fn move_to(&mut self, point: Point) -> Result<(), Error> {
            self.desktop.move_to(point)
        }

        fn click(&mut self) -> Result<(), Error> {
            self.desktop.click()
        }

        fn key(&mut self, chord: &KeyChord) -> Result<(), Error> {
            self.desktop.key(chord)
        }

        fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String> {
            self.desktop.shortcut_labels(shortcut)
        }

        fn type_text(&mut self, text: &str, delay: Duration) -> Result<(), Error> {
            self.desktop.type_text(text, delay)
        }

        fn paste(&mut self, text: &str) -> Result<(), Error> {
            self.desktop.paste(text)
        }

        fn window_at(&mut self, at: Point) -> Result<Option<Window>, Error> {
            self.desktop.window_at(at)
        }

        fn windows(&mut self, limit: Duration) -> Result<Vec<String>, Error> {
            self.desktop.windows(limit)
        }

        fn buttons(&mut self, limit: Duration) -> Result<Vec<Control>, Error> {
            self.desktop.buttons(limit)
        }

        fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
            self.desktop.launchers()
        }

        fn focus(&mut self, app: &AppName, limit: Duration) -> Result<bool, Error> {
            self.desktop.focus(app, limit)
        }

        fn shell(&mut self, command: &ShellCommand, limit: Duration) -> Result<bool, Error> {
            self.desktop.shell(command, limit)
        }

        fn screenshot(&mut self, path: &Path) -> Result<(), Error> {
            self.desktop.screenshot(path)
        }
    }
}
