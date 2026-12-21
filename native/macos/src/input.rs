//! Mouse and keyboard through `CGEvent`, posted where hardware events enter the system, and the clipboard.

use std::thread;
use std::time::{Duration, Instant};

use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSEventType, NSPasteboard, NSPasteboardTypeString,
};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton,
};
use objc2_foundation::{NSPoint, NSString};

use crate::keys::{self, Key, Modifier, Press};

/// How long a key stays down. A short hold delivers presses more reliably than an instant release.
const KEY_HOLD: Duration = Duration::from_millis(15);
/// The pause after a release, before the next event.
const KEY_GAP: Duration = Duration::from_millis(5);
/// How long a move may take to reach the window server, which takes posted events in its own time.
const MOVE_SETTLE: Duration = Duration::from_millis(250);
/// How often a settling move checks the pointer.
const MOVE_CHECK: Duration = Duration::from_millis(1);
/// How long the mouse button stays down in a click.
const CLICK_HOLD: Duration = Duration::from_millis(30);

/// A character no keyboard types, such as a control character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Untypable(pub char);

/// Posts every mouse and keyboard event from one private source, and aims button events at the point it last
/// moved to.
pub struct Poster {
    /// The source of every event. Its state is its own, so each event carries exactly the modifiers it names.
    source: Option<CFRetained<CGEventSource>>,
    /// Where button events land: the point of the last move, or the pointer as the poster found it.
    aim: CGPoint,
}

impl Default for Poster {
    fn default() -> Self {
        Self::new()
    }
}

impl Poster {
    /// A poster with its own event source, aiming where the pointer is.
    #[must_use]
    pub fn new() -> Self {
        let source = CGEventSource::new(CGEventSourceStateID::Private);
        // Let posted events through at once, also right after events from the keyboard and mouse
        CGEventSource::set_local_events_suppression_interval(source.as_deref(), 0.0);
        let (x, y) = pointer();
        Self {
            source,
            aim: CGPoint { x, y },
        }
    }

    /// Moves the pointer to (`x`, `y`) and aims later clicks there. Returns once the pointer reads there too.
    pub fn move_to(&mut self, x: f64, y: f64) {
        self.aim = CGPoint { x, y };
        let event = CGEvent::new_mouse_event(
            self.source.as_deref(),
            CGEventType::MouseMoved,
            self.aim,
            CGMouseButton::Left,
        );
        post(event.as_deref());
        let deadline = Instant::now() + MOVE_SETTLE;
        // Wait while the pointer is on its way and time remains
        while !arrived(pointer(), (x, y)) && Instant::now() < deadline {
            thread::sleep(MOVE_CHECK);
        }
    }

    /// Left-clicks at the point of the last move.
    pub fn click(&self) {
        // Press the button, hold it a moment, then release it
        for (kind, hold) in [
            (CGEventType::LeftMouseDown, CLICK_HOLD),
            (CGEventType::LeftMouseUp, Duration::ZERO),
        ] {
            let event = CGEvent::new_mouse_event(
                self.source.as_deref(),
                kind,
                self.aim,
                CGMouseButton::Left,
            );
            post(event.as_deref());
            thread::sleep(hold);
        }
    }

    /// Presses a chord: its modifiers held, then the named key or the character's key. A name a Mac keyboard lacks
    /// presses nothing.
    pub fn press(&self, modifiers: &[Modifier], key: Key<'_>) {
        // Press a named key or a character
        match key {
            // Send a named key as a keyboard or a system key, and skip a name a Mac keyboard lacks
            Key::Named(name) => match keys::named(name) {
                Some(Press::System(code)) => self.holding(modifiers, |_| tap_system(code)),
                Some(Press::Code(code)) => {
                    self.holding(modifiers, |flags| self.tap(code, flags, None));
                }
                None => {}
            },
            Key::Char(c) => {
                let (code, shift) = keys::character(c).unwrap_or((0, false));
                let mut held = modifiers.to_vec();
                // Hold ⇧ for a shifted character the chord leaves unshifted
                if shift && !held.contains(&Modifier::Shift) {
                    held.push(Modifier::Shift);
                }
                self.holding(&held, |flags| self.tap(code, flags, None));
            }
        }
    }

    /// Types `text`, keystroke `i` starting `i` times `delay` after the first on a monotonic clock, so a slow
    /// keystroke delays none after it. Return and Tab go as their keys, every other character as Unicode text.
    ///
    /// # Errors
    ///
    /// [`Untypable`] for the first character no keyboard types, before anything is typed.
    pub fn type_text(&self, text: &str, delay: Duration) -> Result<(), Untypable> {
        // Refuse the text whole when a character is untypable
        if let Some(c) = text.chars().find(|c| !keys::typable(*c)) {
            return Err(Untypable(c));
        }
        let start = Instant::now();
        // Type each character on its own beat
        for (i, c) in (0_u32..).zip(text.chars()) {
            let due = delay * i;
            // Wait while the keystroke's moment lies ahead
            if let Some(ahead) = due.checked_sub(start.elapsed()) {
                thread::sleep(ahead);
            }
            // Press Return and Tab as keys, and type anything else as text
            match c {
                '\n' => self.tap(0x24, CGEventFlags::empty(), None),
                '\t' => self.tap(0x30, CGEventFlags::empty(), None),
                _ => {
                    let code = keys::character(c).map_or(0, |(code, _)| code);
                    self.tap(code, CGEventFlags::empty(), Some(&c.to_string()));
                }
            }
        }
        Ok(())
    }

    /// Puts `text` on the clipboard and pastes it with the platform's shortcut, ⌘V.
    pub fn paste(&self, text: &str) {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        // SAFETY: `NSPasteboardTypeString` is a constant AppKit defines for every process.
        let kind = unsafe { NSPasteboardTypeString };
        board.setString_forType(&NSString::from_str(text), kind);
        self.press(&[Modifier::Primary], Key::Char('v'));
    }

    /// Holds `modifiers` the way a keyboard does, runs `body` with their flags, then releases them in reverse.
    fn holding(&self, modifiers: &[Modifier], body: impl FnOnce(CGEventFlags)) {
        let mut flags = CGEventFlags::empty();
        // Press each modifier, adding its flag
        for modifier in modifiers {
            flags |= flag(*modifier);
            let event = CGEvent::new_keyboard_event(
                self.source.as_deref(),
                keys::modifier_code(*modifier),
                true,
            );
            CGEvent::set_flags(event.as_deref(), flags);
            post(event.as_deref());
        }
        body(flags);
        // Release the modifiers in reverse, dropping each flag
        for modifier in modifiers.iter().rev() {
            flags &= !flag(*modifier);
            let event = CGEvent::new_keyboard_event(
                self.source.as_deref(),
                keys::modifier_code(*modifier),
                false,
            );
            CGEvent::set_flags(event.as_deref(), flags);
            post(event.as_deref());
        }
    }

    /// One key down then up, with `flags` held and optionally carrying the text it types.
    fn tap(&self, code: u16, flags: CGEventFlags, text: Option<&str>) {
        let units: Vec<u16> = text.map(|t| t.encode_utf16().collect()).unwrap_or_default();
        let length = u64::try_from(units.len()).unwrap_or_default();
        // Press, then release
        for (down, wait) in [(true, KEY_HOLD), (false, KEY_GAP)] {
            let event = CGEvent::new_keyboard_event(self.source.as_deref(), code, down);
            CGEvent::set_flags(event.as_deref(), flags);
            // Attach the typed text when given
            if !units.is_empty() {
                // SAFETY: `units` outlives the call and holds exactly `units.len()` UTF-16 code units.
                unsafe {
                    CGEvent::keyboard_set_unicode_string(event.as_deref(), length, units.as_ptr());
                }
            }
            post(event.as_deref());
            thread::sleep(wait);
        }
    }
}

/// Where the pointer is, in screen points from the top-left corner.
#[must_use]
pub fn pointer() -> (f64, f64) {
    let at = CGEvent::location(CGEvent::new(None).as_deref());
    (at.x, at.y)
}

/// Posts `event` where events from the keyboard and mouse enter the system.
fn post(event: Option<&CGEvent>) {
    CGEvent::post(CGEventTapLocation::HIDEventTap, event);
}

/// Whether the pointer at `at` stands on `target`, within the half point the screen rounds to.
fn arrived(at: (f64, f64), target: (f64, f64)) -> bool {
    (at.0 - target.0).abs() < 0.5 && (at.1 - target.1).abs() < 0.5
}

/// The event flag a held modifier sets.
fn flag(modifier: Modifier) -> CGEventFlags {
    // Name each modifier's flag
    match modifier {
        Modifier::Primary | Modifier::Cmd => CGEventFlags::MaskCommand,
        Modifier::Ctrl => CGEventFlags::MaskControl,
        Modifier::Alt => CGEventFlags::MaskAlternate,
        Modifier::Shift => CGEventFlags::MaskShift,
    }
}

/// Sends a media or brightness key as the system-defined event a keyboard's media keys send.
fn tap_system(code: i32) {
    // Send the key's down state, then its up state
    for (flags, state) in [(0xa00_usize, 0xa_isize), (0xb00, 0xb)] {
        let data = (isize::try_from(code).unwrap_or_default() << 16) | (state << 8);
        let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined,
            NSPoint { x: 0.0, y: 0.0 },
            NSEventModifierFlags(flags),
            0.0,
            0,
            None,
            8,
            data,
            -1,
        );
        let cg = event.and_then(|e| e.CGEvent());
        post(cg.as_deref());
        thread::sleep(KEY_GAP);
    }
}
