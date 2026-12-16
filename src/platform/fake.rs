//! Test doubles for [`Platform`] and [`Recorder`] that record typed calls on a shared virtual clock.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::{CaptureError, Control, Error, Platform, Recorder, Shortcut, Window};
use crate::tape::{AppName, KeyChord, Point, ShellCommand};

/// What the player asked the platform to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    MoveTo(Point),
    Click,
    Key(String),
    Type(String, Duration),
    Paste(String),
    Windows,
    Buttons,
    Launchers,
    Focus(String),
    Shell(String),
    Screenshot(String),
}

/// A platform that records typed calls, answers queries from queues and keeps virtual time.
#[derive(Default)]
pub(crate) struct FakePlatform {
    /// Every call so far, in order.
    pub(crate) calls: Vec<Call>,
    /// Virtual time, shared with a [`FakeRecorder`] made by [`FakePlatform::recorder`].
    pub(crate) clock: Rc<Cell<Duration>>,
    /// Virtual time each query takes.
    pub(crate) query_cost: Duration,
    /// Virtual time each pointer move takes.
    pub(crate) move_cost: Duration,
    /// The window titles each query finds in turn, with none once the queue runs out.
    pub(crate) windows: VecDeque<Vec<String>>,
    /// The buttons each query finds in turn, with none once the queue runs out.
    pub(crate) buttons: VecDeque<Vec<Control>>,
    /// The app launchers, each with its centre.
    pub(crate) launchers: Vec<(String, Point)>,
    /// The windows the first queries find at any point, one per query, before `window` answers the rest.
    pub(crate) windows_first: VecDeque<Option<Window>>,
    /// The window every point lies in once `windows_first` runs out.
    pub(crate) window: Option<Window>,
    /// Whether the app is in front after each focus in turn, with an app behind once the queue runs out.
    pub(crate) focus: VecDeque<bool>,
    /// Whether each command succeeds in turn, with a failure once the queue runs out.
    pub(crate) shell: VecDeque<bool>,
}

impl FakePlatform {
    /// Virtual time so far.
    pub(crate) fn now(&self) -> Duration {
        self.clock.get()
    }

    /// A recorder on this platform's clock.
    pub(crate) fn recorder(&self) -> FakeRecorder {
        FakeRecorder {
            clock: Rc::clone(&self.clock),
            ..FakeRecorder::default()
        }
    }

    /// Moves virtual time on by the duration.
    fn advance(&self, duration: Duration) {
        self.clock.set(self.clock.get() + duration);
    }

    /// Spends one query's time, failing like a real query cut off at `limit`.
    fn query(&mut self, call: Call, limit: Duration) -> Result<(), Error> {
        self.calls.push(call);
        // Stop at the limit when the query takes longer
        if self.query_cost > limit {
            self.advance(limit);
            return Err(Error::TimedOut {
                command: "query".into(),
            });
        }
        self.advance(self.query_cost);
        Ok(())
    }
}

impl Platform for FakePlatform {
    fn sleep(&mut self, duration: Duration) {
        self.advance(duration);
    }

    fn elapsed(&mut self) -> Duration {
        self.now()
    }

    fn pointer(&mut self) -> Result<Point, Error> {
        Ok(Point { x: 0, y: 0 })
    }

    fn move_to(&mut self, point: Point) -> Result<(), Error> {
        self.calls.push(Call::MoveTo(point));
        self.advance(self.move_cost);
        Ok(())
    }

    fn click(&mut self) -> Result<(), Error> {
        self.calls.push(Call::Click);
        Ok(())
    }

    fn key(&mut self, chord: &KeyChord) -> Result<(), Error> {
        self.calls.push(Call::Key(format!("{chord:?}")));
        Ok(())
    }

    fn window_at(&mut self, _at: Point) -> Result<Option<Window>, Error> {
        Ok(self
            .windows_first
            .pop_front()
            .unwrap_or_else(|| self.window.clone()))
    }

    fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String> {
        // Label a chord by its keys and a paste by its name
        match shortcut {
            Shortcut::Chord(chord) => chord.to_string().split('+').map(str::to_owned).collect(),
            Shortcut::Paste => vec!["paste".to_owned()],
        }
    }

    /// Records the text and spends the time its keystrokes take after the first.
    fn type_text(&mut self, text: &str, delay: Duration) -> Result<(), Error> {
        self.calls.push(Call::Type(text.into(), delay));
        let beats = u32::try_from(text.chars().count().saturating_sub(1)).unwrap_or(u32::MAX);
        self.clock
            .set(self.clock.get() + delay.saturating_mul(beats));
        Ok(())
    }

    fn paste(&mut self, text: &str) -> Result<(), Error> {
        self.calls.push(Call::Paste(text.into()));
        Ok(())
    }

    fn windows(&mut self, limit: Duration) -> Result<Vec<String>, Error> {
        self.query(Call::Windows, limit)?;
        Ok(self.windows.pop_front().unwrap_or_default())
    }

    fn buttons(&mut self, limit: Duration) -> Result<Vec<Control>, Error> {
        self.query(Call::Buttons, limit)?;
        Ok(self.buttons.pop_front().unwrap_or_default())
    }

    fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
        self.calls.push(Call::Launchers);
        Ok(self.launchers.clone())
    }

    fn focus(&mut self, app: &AppName, limit: Duration) -> Result<bool, Error> {
        self.query(Call::Focus(app.as_str().into()), limit)?;
        Ok(self.focus.pop_front().unwrap_or(false))
    }

    fn shell(&mut self, command: &ShellCommand, limit: Duration) -> Result<bool, Error> {
        self.query(Call::Shell(command.as_str().into()), limit)?;
        Ok(self.shell.pop_front().unwrap_or(false))
    }

    fn screenshot(&mut self, path: &Path) -> Result<(), Error> {
        self.calls
            .push(Call::Screenshot(path.display().to_string()));
        Ok(())
    }
}

/// What the record stage asked the recorder to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Capture {
    Started(PathBuf),
    Stopped,
    Aborted,
}

/// A recorder that notes its lifecycle and can die after a number of checks.
#[derive(Default)]
pub(crate) struct FakeRecorder {
    /// Every step of the lifecycle so far, in order.
    pub(crate) events: Vec<Capture>,
    clock: Rc<Cell<Duration>>,
    /// Checks that pass before capture dies on its own. `None` keeps capture alive.
    pub(crate) dies_after: Option<usize>,
    checks: usize,
}

impl Recorder for FakeRecorder {
    fn start(&mut self, out: &Path) -> Result<(), CaptureError> {
        self.events.push(Capture::Started(out.to_owned()));
        Ok(())
    }

    fn check(&mut self) -> Result<(), CaptureError> {
        self.checks += 1;
        // Fail every check past the number that pass, and pass the rest
        match self.dies_after {
            Some(limit) if self.checks > limit => Err(CaptureError::Exit {
                program: "fake recorder".into(),
                code: Some(1),
                detail: String::new(),
            }),
            _ => Ok(()),
        }
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.events.push(Capture::Stopped);
        Ok(())
    }

    fn abort(&mut self) {
        self.events.push(Capture::Aborted);
    }

    fn clock(&self) -> Duration {
        self.clock.get()
    }

    fn raw_extension(&self) -> &'static str {
        "mkv"
    }
}
