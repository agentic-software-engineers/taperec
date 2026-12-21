//! Plays tape steps on a desktop: timing, glides and waits, through a [`Platform`].

use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use crate::motion;
pub use crate::platform::Error;
use crate::platform::{pick_control, Platform, Shortcut};
use crate::tape::{
    AppName, ControlLabel, KeyChord, LauncherName, Point, Rect, ShellCommand, Step, Target,
    WindowName,
};

/// Pointer updates per second while gliding.
const MOVE_RATE_HZ: u32 = 60;
/// How long the pointer rests on a target before pressing, so the app has seen it arrive.
const HOVER: Duration = Duration::from_millis(150);
/// How often waits on the screen poll.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// The longest a step runs between checks that the recording is alive.
const ALIVE_INTERVAL: Duration = Duration::from_secs(1);
/// How often `WaitUntil` reruns its command.
pub(crate) const UNTIL_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Drives a desktop, tracking speed settings between steps.
pub struct Desktop<P: Platform> {
    platform: P,
    typing_delay: Duration,
    move_duration: Duration,
}

impl<P: Platform> Desktop<P> {
    /// A desktop at the default typing and glide speeds.
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            typing_delay: Duration::from_millis(50),
            move_duration: Duration::from_millis(600),
        }
    }

    /// The window under `at`, if the platform finds one. A failed query counts as an empty answer, as the
    /// window only shapes how a recording is framed.
    pub fn window_at(&mut self, at: Point) -> Option<Rect> {
        self.platform
            .window_at(at)
            .ok()
            .flatten()
            .map(|window| window.frame)
    }

    /// How the platform labels `shortcut` on its keycaps.
    #[must_use]
    pub fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String> {
        self.platform.shortcut_labels(shortcut)
    }

    /// Consumes the desktop, returning its platform.
    pub fn into_platform(self) -> P {
        self.platform
    }

    /// Plays one step, ending it early once `alive` reports false.
    ///
    /// # Errors
    ///
    /// As [`Desktop::play`], plus [`Error::Interrupted`] once `alive` reports false.
    pub fn play_while(
        &mut self,
        step: &Step,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<(), Error> {
        // Carry out the step, or keep its setting for the steps after it
        match step {
            Step::TypingSpeed(delay) => self.typing_delay = *delay,
            Step::MoveDuration(duration) => self.move_duration = *duration,
            Step::Sleep(duration) => self.sleep_while(*duration, alive)?,
            Step::MoveTo(target) => self.glide(target, alive)?,
            Step::Click(target) => {
                self.glide(target, alive)?;
                self.platform.sleep(HOVER);
                self.platform.click()?;
            }
            Step::WaitWindow { name, timeout } => self.wait_window(name, *timeout, alive)?,
            Step::WaitUntil {
                command,
                fail_when,
                timeout,
            } => self.wait_until(command, fail_when.as_ref(), *timeout, alive)?,
            Step::Focus { app, timeout } => self.focus(app, *timeout, alive)?,
            // Leave the markers of the recording to the caller, which times them
            Step::Warp { .. }
            | Step::EndWarp
            | Step::Chapter(_)
            | Step::Caption(_)
            | Step::Zoom(_)
            | Step::Mark { .. } => {}
            Step::Type(text) => self.type_text(text)?,
            Step::Paste(text) => self.platform.paste(text)?,
            Step::Key(chord) => self.press(chord)?,
        }
        Ok(())
    }

    /// Plays one step.
    ///
    /// # Errors
    ///
    /// Fails if the platform fails or a wait times out.
    pub fn play(&mut self, step: &Step) -> Result<(), Error> {
        self.play_while(step, &mut || true)
    }

    /// Saves the screen to `path` as PNG, silently.
    ///
    /// # Errors
    ///
    /// Fails if the capture fails.
    pub fn screenshot(&mut self, path: &str) -> Result<(), Error> {
        self.platform.screenshot(Path::new(path))
    }

    /// Sleeps for `duration` in slices of at most [`ALIVE_INTERVAL`], checking `alive` before each.
    fn sleep_while(
        &mut self,
        duration: Duration,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<(), Error> {
        let start = self.platform.elapsed();
        // Sleep in slices until the duration has passed
        loop {
            // Stop once the recording has ended
            if !alive() {
                return Err(Error::Interrupted);
            }
            let left = duration.saturating_sub(self.platform.elapsed().saturating_sub(start));
            // Finish once the time is up
            if left.is_zero() {
                return Ok(());
            }
            self.platform.sleep(left.min(ALIVE_INTERVAL));
        }
    }

    /// Sleeps until `offset` after `start` on the platform's clock.
    fn sleep_until(&mut self, start: Duration, offset: Duration) {
        let passed = self.platform.elapsed().saturating_sub(start);
        let remaining = offset.saturating_sub(passed);
        // Sleep only while the moment lies ahead
        if !remaining.is_zero() {
            self.platform.sleep(remaining);
        }
    }

    /// Types `text` in one platform call, paced by the typing delay.
    fn type_text(&mut self, text: &str) -> Result<(), Error> {
        self.platform.type_text(text, self.typing_delay)
    }

    fn press(&mut self, chord: &KeyChord) -> Result<(), Error> {
        self.platform.key(chord)
    }

    /// Moves the pointer to `target` along an eased path at [`MOVE_RATE_HZ`].
    fn glide(&mut self, target: &Target, alive: &mut dyn FnMut() -> bool) -> Result<(), Error> {
        let to = self.locate(target, alive)?;
        let from = self.platform.pointer()?;
        let ticks = self.move_duration.as_millis() * u128::from(MOVE_RATE_HZ) / 1000;
        let steps =
            NonZeroU32::new(u32::try_from(ticks).unwrap_or(u32::MAX)).unwrap_or(NonZeroU32::MIN);
        let points = motion::path(from, to, steps);
        let start = self.platform.elapsed();
        let mut i = 1;
        // Step the pointer along the path until it arrives
        loop {
            // Make each move at its fixed offset from the glide's start
            self.sleep_until(start, self.move_duration * i / steps.get());
            let point = usize::try_from(i - 1).ok().and_then(|n| points.get(n));
            self.platform.move_to(point.copied().unwrap_or(to))?;
            // Finish on the last point
            if i == steps.get() {
                return Ok(());
            }
            // Skip points already due so slow moves keep the glide's duration
            let elapsed = self.platform.elapsed().saturating_sub(start).as_nanos();
            let due = elapsed * u128::from(steps.get()) / self.move_duration.as_nanos().max(1);
            i = u32::try_from(due)
                .unwrap_or(u32::MAX)
                .clamp(i + 1, steps.get());
        }
    }

    /// Where `target` is on screen, waiting for a button to appear.
    ///
    /// # Errors
    ///
    /// [`Error::NotALauncher`], [`Error::ControlNotFound`], [`Error::Covered`] or a failed query.
    pub fn locate(
        &mut self,
        target: &Target,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<Point, Error> {
        // Find the point the way the target kind asks
        match target {
            Target::Point(point) => Ok(*point),
            Target::Launcher(name) => self.launcher_point(name),
            Target::Control { label, timeout } => self.control_point(label, *timeout, alive),
        }
    }

    /// The centre of the launcher called `name`, from the launchers' own geometry.
    fn launcher_point(&mut self, name: &LauncherName) -> Result<Point, Error> {
        self.platform
            .launchers()?
            .into_iter()
            .find_map(|(item, centre)| (item == name.name()).then_some(centre))
            .ok_or_else(|| Error::NotALauncher(name.name().to_owned()))
    }

    /// Polls until a window shows a button labelled `label` and a click on its centre reaches the button's own
    /// app, then returns that centre.
    ///
    /// A label shown by several apps resolves to the frontmost one's. A button that stays under another app's
    /// window until the timeout reports that app.
    fn control_point(
        &mut self,
        label: &ControlLabel,
        timeout: Duration,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<Point, Error> {
        let mut covered = None;
        let found = self.poll(POLL_INTERVAL, timeout, alive, |platform, limit| {
            covered = None;
            let Some(control) = pick_control(&platform.buttons(limit)?, label.as_str())? else {
                return Ok(None);
            };
            // Take the centre when the button's app owns the topmost window there, or when the spot reads as empty
            match platform.window_at(control.centre)? {
                Some(window) if window.app != control.app => {
                    covered = Some(Error::Covered {
                        label: label.as_str().to_owned(),
                        app: control.app,
                        by: window.app,
                    });
                    Ok(None)
                }
                _ => Ok(Some(control.centre)),
            }
        })?;
        found.ok_or_else(|| {
            covered.unwrap_or_else(|| Error::ControlNotFound(label.as_str().to_owned()))
        })
    }

    /// Activates `app` and polls until the platform reports it frontmost.
    fn focus(
        &mut self,
        app: &AppName,
        timeout: Duration,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<(), Error> {
        self.poll(POLL_INTERVAL, timeout, alive, |platform, limit| {
            Ok(platform.focus(app, limit)?.then_some(()))
        })?
        .ok_or_else(|| Error::NotFrontmost(app.as_str().to_owned()))
    }

    /// Polls until a visible window's title contains `name`, ignoring case.
    fn wait_window(
        &mut self,
        name: &WindowName,
        timeout: Duration,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<(), Error> {
        let needle = name.as_str().to_lowercase();
        self.poll(POLL_INTERVAL, timeout, alive, |platform, limit| {
            let titles = platform.windows(limit)?;
            Ok(titles
                .iter()
                .any(|title| title.to_lowercase().contains(&needle))
                .then_some(()))
        })?
        .ok_or_else(|| Error::WindowNotFound(name.as_str().to_owned()))
    }

    /// Polls the shell command until it succeeds, or until `fail_when` succeeds first.
    fn wait_until(
        &mut self,
        command: &ShellCommand,
        fail_when: Option<&ShellCommand>,
        timeout: Duration,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<(), Error> {
        self.poll(UNTIL_POLL_INTERVAL, timeout, alive, |platform, limit| {
            let started = platform.elapsed();
            // Finish once the command succeeds
            if platform.shell(command, limit)? {
                return Ok(Some(()));
            }
            // Try again later when the wait has its success check alone
            let Some(fail_when) = fail_when else {
                return Ok(None);
            };
            // Share the attempt's time limit with the failure check
            let spent = platform.elapsed().saturating_sub(started);
            let left = limit.saturating_sub(spent);
            // Fail the wait once the failure check succeeds
            if platform.shell(fail_when, left)? {
                return Err(Error::WaitFailed {
                    command: command.as_str().to_owned(),
                    fail_when: fail_when.as_str().to_owned(),
                });
            }
            Ok(None)
        })?
        .ok_or_else(|| Error::ConditionNotMet(command.as_str().to_owned()))
    }

    /// Reruns `attempt` every `interval` until it finds something or `timeout` passes.
    ///
    /// Each attempt gets the time left as its limit. One cut off at the deadline ends the wait.
    fn poll<T>(
        &mut self,
        interval: Duration,
        timeout: Duration,
        alive: &mut dyn FnMut() -> bool,
        mut attempt: impl FnMut(&mut P, Duration) -> Result<Option<T>, Error>,
    ) -> Result<Option<T>, Error> {
        let deadline = self.platform.elapsed().saturating_add(timeout);
        // Attempt until something shows or the deadline passes
        loop {
            // Stop once the recording has ended
            if !alive() {
                return Err(Error::Interrupted);
            }
            let left = deadline.saturating_sub(self.platform.elapsed());
            // End the wait on a find, an error or an attempt cut off at the deadline
            match attempt(&mut self.platform, left) {
                Err(Error::TimedOut { .. }) => return Ok(None),
                Err(error) => return Err(error),
                Ok(Some(found)) => return Ok(Some(found)),
                Ok(None) => {}
            }
            let now = self.platform.elapsed();
            // Give up once the deadline passes
            if now >= deadline {
                return Ok(None);
            }
            self.platform
                .sleep(interval.min(deadline.saturating_sub(now)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::fixture::{
        ABSENT_BUTTON, APP, BUTTON, OTHER_APP, OTHER_WINDOW, OUTPUT, STUCK_COMMAND,
    };
    use crate::platform::fake::{Call, FakePlatform};
    use crate::platform::{Control, Window};
    use crate::tape;

    /// Plays a tape of the given steps on the platform and hands the platform back for inspection.
    fn play(platform: FakePlatform, items: &str) -> Result<FakePlatform, Error> {
        let steps = tape::parse(&format!("version: 1\noutput: {OUTPUT}\nsteps:\n{items}"))
            .unwrap()
            .steps;
        let mut desktop = Desktop::new(platform);
        // Play every step, stopping at the first that fails
        for step in &steps {
            desktop.play(step)?;
        }
        Ok(desktop.into_platform())
    }

    /// A button of the app with the label, centred on the point.
    fn button(app: &str, frontmost: bool, label: &str, x: u32, y: u32) -> Control {
        Control {
            app: app.into(),
            frontmost,
            label: label.into(),
            centre: Point { x, y },
        }
    }

    /// The points the pointer moved to, in order.
    fn moves(platform: &FakePlatform) -> Vec<Point> {
        platform
            .calls
            .iter()
            // Keep the moves and pass over every other call
            .filter_map(|call| match call {
                Call::MoveTo(point) => Some(*point),
                _ => None,
            })
            .collect()
    }

    // A click glides to its point at sixty steps a second, rests, and then clicks.
    #[test]
    fn clicks_glide_at_sixty_hz_then_rest_and_click() {
        let platform = play(
            FakePlatform::default(),
            "  - set: { moveDuration: 500ms }\n  - click: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();

        let moves = moves(&platform);
        assert_eq!(moves.len(), 30);
        assert_eq!(moves.last(), Some(&Point { x: 900, y: 600 }));
        assert_eq!(platform.calls.last(), Some(&Call::Click));
        assert_eq!(platform.now(), Duration::from_millis(500) + HOVER);
    }

    // A click waits for its button and then takes the one in the frontmost app.
    #[test]
    fn buttons_are_awaited_then_the_frontmost_one_is_clicked() {
        let platform = FakePlatform {
            buttons: VecDeque::from([
                vec![],
                vec![
                    button(OTHER_APP, false, BUTTON, 10, 10),
                    button(APP, true, BUTTON, 500, 400),
                ],
            ]),
            ..FakePlatform::default()
        };

        let platform = play(
            platform,
            &format!("  - click: {{ button: {BUTTON}, timeout: 5s }}\n"),
        )
        .unwrap();

        assert_eq!(
            platform
                .calls
                .iter()
                .filter(|c| **c == Call::Buttons)
                .count(),
            2
        );
        assert_eq!(moves(&platform).last(), Some(&Point { x: 500, y: 400 }));
    }

    // A click on a button that stays away ends at its timeout and names the button.
    #[test]
    fn a_button_that_stays_away_times_out() {
        let err = play(
            FakePlatform::default(),
            &format!("  - click: {{ button: {ABSENT_BUTTON}, timeout: 1s }}\n"),
        )
        .err();

        assert_eq!(err, Some(Error::ControlNotFound(ABSENT_BUTTON.into())));
    }

    /// A window of `app` that spans every point the tests aim at.
    fn spanning(app: &str) -> Window {
        Window {
            app: app.into(),
            frame: tape::Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 800,
            },
        }
    }

    // A button under another app's window until the timeout stops the click before the pointer moves, naming
    // both apps.
    #[test]
    fn a_button_under_another_apps_window_stops_the_click() {
        let platform = FakePlatform {
            buttons: VecDeque::from(vec![vec![button(APP, false, BUTTON, 500, 400)]; 20]),
            window: Some(spanning(OTHER_APP)),
            ..FakePlatform::default()
        };

        let err = play(
            platform,
            &format!("  - click: {{ button: {BUTTON}, timeout: 1s }}\n"),
        )
        .err();

        assert_eq!(
            err,
            Some(Error::Covered {
                label: BUTTON.into(),
                app: APP.into(),
                by: OTHER_APP.into(),
            })
        );
    }

    // A button the other app's window uncovers within the timeout is clicked.
    #[test]
    fn a_button_uncovered_in_time_is_clicked() {
        let platform = FakePlatform {
            buttons: VecDeque::from(vec![vec![button(APP, false, BUTTON, 500, 400)]; 20]),
            windows_first: VecDeque::from([Some(spanning(OTHER_APP)), Some(spanning(OTHER_APP))]),
            window: Some(spanning(APP)),
            ..FakePlatform::default()
        };

        let platform = play(
            platform,
            &format!("  - click: {{ button: {BUTTON}, timeout: 5s }}\n"),
        )
        .unwrap();

        assert_eq!(moves(&platform).last(), Some(&Point { x: 500, y: 400 }));
        assert_eq!(platform.calls.last(), Some(&Call::Click));
    }

    // The glide time includes the time the moves themselves take.
    #[test]
    fn glide_time_includes_the_moves_themselves() {
        let platform = FakePlatform {
            move_cost: Duration::from_millis(10),
            ..FakePlatform::default()
        };

        let platform = play(
            platform,
            "  - set: { moveDuration: 500ms }\n  - moveTo: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();

        // Allow 500 ms of glide and the last move
        assert!(
            platform.now() <= Duration::from_millis(520),
            "{:?}",
            platform.now()
        );
        assert_eq!(moves(&platform).len(), 30);
    }

    // Slow moves skip points so the glide ends on time at its target.
    #[test]
    fn slow_moves_skip_points_to_keep_the_glide_on_time() {
        let platform = FakePlatform {
            move_cost: Duration::from_millis(100),
            ..FakePlatform::default()
        };

        let platform = play(
            platform,
            "  - set: { moveDuration: 700ms }\n  - moveTo: { point: { x: 900, y: 600 } }\n",
        )
        .unwrap();

        // Allow the glide and one move that starts just before its time and runs past it
        assert!(
            platform.now() <= Duration::from_millis(1000),
            "{:?}",
            platform.now()
        );
        assert!(
            moves(&platform).len() <= 8,
            "{} moves",
            moves(&platform).len()
        );
        assert_eq!(moves(&platform).last(), Some(&Point { x: 900, y: 600 }));
    }

    // Launcher targets take their points from the platform.
    #[test]
    fn launcher_targets_take_their_points_from_the_platform() {
        let platform = FakePlatform {
            launchers: vec![(APP.into(), Point { x: 1522, y: 1028 })],
            ..FakePlatform::default()
        };

        let platform = play(platform, &format!("  - moveTo: {{ launcher: {APP} }}\n")).unwrap();

        assert_eq!(moves(&platform).last(), Some(&Point { x: 1522, y: 1028 }));
    }

    // A launcher target outside the launchers on screen names its app.
    #[test]
    fn a_launcher_target_outside_the_launchers_names_its_app() {
        let err = play(
            FakePlatform::default(),
            &format!("  - click: {{ launcher: {OTHER_APP} }}\n"),
        )
        .err();

        assert_eq!(err, Some(Error::NotALauncher(OTHER_APP.into())));
    }

    // A focus asks again until the app is in front.
    #[test]
    fn focus_polls_until_the_app_is_in_front() {
        let platform = FakePlatform {
            focus: VecDeque::from([false, true]),
            ..FakePlatform::default()
        };

        let platform = play(platform, &format!("  - focus: {APP}\n")).unwrap();

        assert_eq!(
            platform.calls,
            [Call::Focus(APP.into()), Call::Focus(APP.into())]
        );
        assert_eq!(platform.now(), POLL_INTERVAL);
    }

    // A window wait matches a title in any case.
    #[test]
    fn window_waits_match_titles_ignoring_case() {
        let platform = FakePlatform {
            windows: VecDeque::from([vec![OTHER_WINDOW.into()], vec!["VISUAL Studio Code".into()]]),
            ..FakePlatform::default()
        };

        let platform = play(platform, "  - waitWindow: { title: visual studio }\n").unwrap();

        assert_eq!(platform.calls, [Call::Windows, Call::Windows]);
    }

    // A query that hangs ends its wait at the deadline.
    #[test]
    fn a_hanging_query_ends_its_wait_at_the_deadline() {
        let platform = FakePlatform {
            query_cost: Duration::from_secs(600),
            ..FakePlatform::default()
        };

        let err = play(
            platform,
            &format!("  - waitUntil: {{ command: \"{STUCK_COMMAND}\", timeout: 1m }}\n"),
        )
        .err();

        assert_eq!(err, Some(Error::ConditionNotMet(STUCK_COMMAND.into())));
    }

    // A command wait runs its command again until it succeeds.
    #[test]
    fn shell_waits_poll_until_success() {
        let platform = FakePlatform {
            shell: VecDeque::from([false, false, true]),
            ..FakePlatform::default()
        };

        let platform = play(platform, "  - waitUntil: { command: test -f x }\n").unwrap();

        assert_eq!(platform.calls.len(), 3);
        assert_eq!(platform.now(), UNTIL_POLL_INTERVAL * 2);
    }

    // A failure check that passes ends the wait at once.
    #[test]
    fn a_failure_check_ends_the_wait_at_once() {
        let platform = FakePlatform {
            // Answer each round as the pair of ready and failed, first both false and then failed alone
            shell: VecDeque::from([false, false, false, true]),
            ..FakePlatform::default()
        };
        let mut desktop = Desktop::new(platform);
        let tape = format!("version: 1\noutput: {OUTPUT}\nsteps:\n  - waitUntil: {{ command: test -f ok, failWhen: test -f broken, timeout: 60m }}\n");

        let err = tape::parse(&tape)
            .unwrap()
            .steps
            .iter()
            .try_for_each(|s| desktop.play(s))
            .err();

        assert_eq!(
            err,
            Some(Error::WaitFailed {
                command: "test -f ok".into(),
                fail_when: "test -f broken".into(),
            })
        );
        let platform = desktop.into_platform();
        assert_eq!(
            platform.calls,
            [
                Call::Shell("test -f ok".into()),
                Call::Shell("test -f broken".into()),
                Call::Shell("test -f ok".into()),
                Call::Shell("test -f broken".into()),
            ]
        );
        assert_eq!(platform.now(), UNTIL_POLL_INTERVAL);
    }

    // A command that succeeds ends the wait before its failure check runs.
    #[test]
    fn success_wins_over_a_failure_check() {
        let platform = FakePlatform {
            shell: VecDeque::from([true, true]),
            ..FakePlatform::default()
        };

        let platform = play(
            platform,
            "  - waitUntil: { command: test -f ok, failWhen: test -f broken }\n",
        )
        .unwrap();

        assert_eq!(platform.calls, [Call::Shell("test -f ok".into())]);
    }

    // A failure check that keeps failing leaves the wait to its timeout.
    #[test]
    fn a_failure_check_that_keeps_failing_leaves_the_timeout() {
        let err = play(
            FakePlatform::default(),
            "  - waitUntil: { command: test -f ok, failWhen: test -f broken, timeout: 2s }\n",
        )
        .err();

        assert_eq!(err, Some(Error::ConditionNotMet("test -f ok".into())));
    }

    // Typing hands the whole text to the platform with the typing delay.
    #[test]
    fn typing_hands_the_text_over_in_one_call() {
        let platform = play(
            FakePlatform::default(),
            "  - set: { typingSpeed: 80ms }\n  - type: hi!\n",
        )
        .unwrap();

        assert_eq!(
            platform.calls,
            [Call::Type("hi!".into(), Duration::from_millis(80))]
        );
        assert_eq!(platform.now(), Duration::from_millis(160));
    }

    // Pastes and keys go straight to the platform.
    #[test]
    fn paste_and_keys_go_straight_to_the_platform() {
        let platform = play(
            FakePlatform::default(),
            "  - paste: git clone x\n  - key: primary+k\n",
        )
        .unwrap();

        assert_eq!(platform.calls.len(), 2);
        assert_eq!(platform.calls[0], Call::Paste("git clone x".into()));
        assert!(matches!(&platform.calls[1], Call::Key(chord) if chord.contains("Primary")));
    }

    // A wait stops once the recording ends.
    #[test]
    fn waits_stop_when_the_recording_ends() {
        let mut desktop = Desktop::new(FakePlatform::default());
        let steps = tape::parse(&format!(
            "version: 1\noutput: {OUTPUT}\nsteps:\n  - waitUntil: {{ command: x, timeout: 1m }}\n"
        ))
        .unwrap()
        .steps;

        let err = desktop.play_while(&steps[0], &mut || false).err();

        assert_eq!(err, Some(Error::Interrupted));
    }

    // A warp marker leaves the desktop untouched.
    #[test]
    fn warp_markers_touch_nothing() {
        let platform = play(
            FakePlatform::default(),
            "  - warp: { length: 1s, steps: [] }\n",
        )
        .unwrap();

        assert_eq!(platform.calls, []);
    }
}
