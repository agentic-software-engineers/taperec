//! The macOS desktop through Apple's own frameworks: every input and query is a call within this process.

use std::path::Path;
use std::time::Duration;

use taperec_macos::access::{self, Frame};
use taperec_macos::input::{self, Poster};
use taperec_macos::keys;

use super::shortcut_labels;
use crate::platform::{Control, Error, Platform, Shortcut, Window};
use crate::process::Runner;
use crate::tape::{AppName, Key, KeyChord, Modifier, Point, Rect, ShellCommand};

/// How long a screenshot may take.
const SCREENSHOT_LIMIT: Duration = Duration::from_secs(30);

/// The macOS desktop, with a [`Poster`] for input and a [`Runner`] for the clock, the shell and screenshots.
pub struct MacDesktop<R: Runner> {
    poster: Poster,
    runner: R,
}

impl<R: Runner> MacDesktop<R> {
    /// The desktop of this Mac.
    ///
    /// # Errors
    ///
    /// [`Error::Untrusted`] while the process lacks Accessibility access, which input and queries need.
    pub fn new(runner: R) -> Result<Self, Error> {
        // Require Accessibility access before playing anything
        if access::trusted() {
            Ok(Self {
                poster: Poster::new(),
                runner,
            })
        } else {
            Err(Error::Untrusted)
        }
    }
}

impl<R: Runner> Platform for MacDesktop<R> {
    fn sleep(&mut self, duration: Duration) {
        self.runner.sleep(duration);
    }

    fn elapsed(&mut self) -> Duration {
        self.runner.elapsed()
    }

    fn pointer(&mut self) -> Result<Point, Error> {
        let (x, y) = input::pointer();
        Ok(Point {
            x: coordinate(x),
            y: coordinate(y),
        })
    }

    fn move_to(&mut self, point: Point) -> Result<(), Error> {
        self.poster.move_to(f64::from(point.x), f64::from(point.y));
        Ok(())
    }

    fn click(&mut self) -> Result<(), Error> {
        self.poster.click();
        Ok(())
    }

    fn key(&mut self, chord: &KeyChord) -> Result<(), Error> {
        let modifiers: Vec<keys::Modifier> =
            chord.modifiers().iter().map(|m| modifier(*m)).collect();
        // Hand a character over as is and a named key by its name
        let key = match chord.key() {
            Key::Char(c) => keys::Key::Char(*c),
            Key::Named(name) => keys::Key::Named(name),
        };
        self.poster.press(&modifiers, key);
        Ok(())
    }

    fn shortcut_labels(&self, shortcut: Shortcut<'_>) -> Vec<String> {
        shortcut_labels(shortcut)
    }

    fn type_text(&mut self, text: &str, delay: Duration) -> Result<(), Error> {
        self.poster
            .type_text(text, delay)
            .map_err(|input::Untypable(c)| Error::Untypable {
                text: text.to_owned(),
                detail: format!("cannot type {c:?}"),
            })
    }

    fn paste(&mut self, text: &str) -> Result<(), Error> {
        self.poster.paste(text);
        Ok(())
    }

    fn window_at(&mut self, at: Point) -> Result<Option<Window>, Error> {
        Ok(
            access::window_at(f64::from(at.x), f64::from(at.y)).map(|window| Window {
                app: window.app,
                frame: rect(window.frame),
            }),
        )
    }

    fn windows(&mut self, _limit: Duration) -> Result<Vec<String>, Error> {
        Ok(access::window_titles())
    }

    fn buttons(&mut self, _limit: Duration) -> Result<Vec<Control>, Error> {
        Ok(access::buttons()
            .into_iter()
            .map(|button| Control {
                app: button.app,
                frontmost: button.frontmost,
                label: button.label,
                centre: centre(button.frame),
            })
            .collect())
    }

    fn launchers(&mut self) -> Result<Vec<(String, Point)>, Error> {
        let items = access::dock_items().map_err(|error| Error::Unreadable {
            what: error.what,
            detail: format!("AXError {}", error.code),
        })?;
        Ok(items
            .into_iter()
            .map(|(name, frame)| (name, centre(frame)))
            .collect())
    }

    fn focus(&mut self, app: &AppName, _limit: Duration) -> Result<bool, Error> {
        Ok(access::focus(app.as_str()))
    }

    fn shell(&mut self, command: &ShellCommand, limit: Duration) -> Result<bool, Error> {
        // Treat a command that ran and failed as false, and every other failure as an error
        match self.runner.run("sh", &["-c", command.as_str()], limit) {
            Ok(_) => Ok(true),
            Err(Error::Exit { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn screenshot(&mut self, path: &Path) -> Result<(), Error> {
        let path = path.to_string_lossy();
        self.runner
            .run("screencapture", &["-x", &path], SCREENSHOT_LIMIT)
            .map(drop)
    }
}

/// The key a tape's modifier holds.
fn modifier(modifier: Modifier) -> keys::Modifier {
    // Name the same key on both sides
    match modifier {
        Modifier::Primary => keys::Modifier::Primary,
        Modifier::Meta => keys::Modifier::Cmd,
        Modifier::Ctrl => keys::Modifier::Ctrl,
        Modifier::Alt => keys::Modifier::Alt,
        Modifier::Shift => keys::Modifier::Shift,
    }
}

/// A screen coordinate as a whole pixel of zero or more.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the coordinate is rounded and clamped to the screen first"
)]
fn coordinate(value: f64) -> u32 {
    value.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// A frame clamped to the screen's whole pixels.
fn rect(frame: Frame) -> Rect {
    let whole = |v: i64| u32::try_from(v.max(0)).unwrap_or(u32::MAX);
    Rect {
        x: whole(frame.x),
        y: whole(frame.y),
        width: whole(frame.width),
        height: whole(frame.height),
    }
}

/// The centre of a frame.
fn centre(frame: Frame) -> Point {
    let whole = |v: i64| u32::try_from(v.max(0)).unwrap_or(u32::MAX);
    Point {
        x: whole(frame.x + frame.width / 2),
        y: whole(frame.y + frame.height / 2),
    }
}
