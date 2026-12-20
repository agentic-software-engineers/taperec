//! What is on screen, and bringing apps forward, through the Accessibility API and `NSWorkspace`.

use std::path::Path;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
    NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    kCFRunLoopDefaultMode, CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFRunLoop,
    CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerName,
    kCGWindowOwnerPID, CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo,
    CGWindowListOption,
};
use objc2_foundation::{NSString, NSURL};

/// Where apps are installed, the folders taperec's action looks in too.
const APP_FOLDERS: [&str; 3] = [
    "/Applications",
    "/System/Applications",
    "/System/Applications/Utilities",
];
/// How deep groups, split groups and sheets are searched for buttons.
const BUTTON_DEPTH: u32 = 3;

/// A frame on screen, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Its left edge.
    pub x: i64,
    /// Its top edge.
    pub y: i64,
    /// Its width.
    pub width: i64,
    /// Its height.
    pub height: i64,
}

/// A window and the app it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// The app that owns it.
    pub app: String,
    /// Where it is.
    pub frame: Frame,
}

/// A labelled button in an app's window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// The app it belongs to.
    pub app: String,
    /// Whether that app is frontmost.
    pub frontmost: bool,
    /// Its label.
    pub label: String,
    /// Where it is.
    pub frame: Frame,
}

/// A failed accessibility read: what was read, and the `AXError` code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessError {
    /// What the read was for.
    pub what: &'static str,
    /// The `AXError` code, or 0 when the element itself is missing.
    pub code: i32,
}

/// Whether the process may drive the desktop through accessibility.
#[must_use]
pub fn trusted() -> bool {
    // SAFETY: the call reads the process's own trust and takes no arguments.
    unsafe { AXIsProcessTrusted() }
}

/// The running apps, fresh: `NSWorkspace` updates its list on the run loop, so the loop turns once first.
fn running() -> Vec<Retained<NSRunningApplication>> {
    // SAFETY: the default mode is a constant Core Foundation defines for every process.
    let mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(mode, 0.0, true);
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .to_vec()
}

/// The process of the frontmost app, read live from accessibility, which answers without waiting for the run loop.
fn frontmost_pid() -> Option<i32> {
    // SAFETY: the system-wide element takes no arguments and is valid in every process.
    let system = unsafe { AXUIElement::new_system_wide() };
    let front = read(&system, "AXFocusedApplication").ok()?;
    let front = front.downcast_ref::<AXUIElement>()?;
    let mut pid = 0;
    // SAFETY: `pid` is a valid place for the element's process identifier.
    let error = unsafe { front.pid(NonNull::from(&mut pid)) };
    (error == AXError::Success).then_some(pid)
}

/// An app's accessibility element.
fn element(app: &NSRunningApplication) -> CFRetained<AXUIElement> {
    // SAFETY: the process identifier comes from a running application.
    unsafe { AXUIElement::new_application(app.processIdentifier()) }
}

/// The value of `attribute`, or the `AXError` that failed its read.
fn read(element: &AXUIElement, attribute: &'static str) -> Result<CFRetained<CFType>, AXError> {
    let mut value: *const CFType = std::ptr::null();
    let name = CFString::from_static_str(attribute);
    // SAFETY: `value` is a valid place for the copied value, which the call retains for the caller.
    let error = unsafe { element.copy_attribute_value(&name, NonNull::from(&mut value)) };
    let value = NonNull::new(value.cast_mut())
        .filter(|_| error == AXError::Success)
        .ok_or(error)?;
    // SAFETY: a successful copy hands over a retained, non-null Core Foundation object.
    Ok(unsafe { CFRetained::from_raw(value) })
}

fn string(element: &AXUIElement, attribute: &'static str) -> Option<String> {
    read(element, attribute)
        .ok()?
        .downcast_ref::<CFString>()
        .map(ToString::to_string)
}

fn elements(element: &AXUIElement, attribute: &'static str) -> Vec<CFRetained<AXUIElement>> {
    read(element, attribute)
        .map(|value| list(&value))
        .unwrap_or_default()
}

fn frame(element: &AXUIElement) -> Option<Frame> {
    let position = read(element, "AXPosition").ok()?;
    let size = read(element, "AXSize").ok()?;
    let mut point = CGPoint { x: 0.0, y: 0.0 };
    let mut extent = CGSize {
        width: 0.0,
        height: 0.0,
    };
    let position = position.downcast_ref::<AXValue>()?;
    let size = size.downcast_ref::<AXValue>()?;
    // SAFETY: the position is an AXValue, unpacked into a point as the type it names.
    let placed = unsafe { position.value(AXValueType::CGPoint, NonNull::from(&mut point).cast()) };
    // SAFETY: the size is an AXValue, unpacked into a size as the type it names.
    let sized = unsafe { size.value(AXValueType::CGSize, NonNull::from(&mut extent).cast()) };
    let unpacked = placed && sized;
    unpacked.then(|| Frame {
        x: whole(point.x),
        y: whole(point.y),
        width: whole(extent.width),
        height: whole(extent.height),
    })
}

/// A coordinate in whole points.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "screen coordinates lie far within i64's range"
)]
fn whole(value: f64) -> i64 {
    value.round() as i64
}

/// The titles of the windows of regular apps.
#[must_use]
pub fn window_titles() -> Vec<String> {
    running()
        .iter()
        .filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .flat_map(|app| elements(&element(app), "AXWindows"))
        .filter_map(|window| string(&window, "AXTitle"))
        .filter(|title| !title.is_empty())
        .collect()
}

/// The topmost app window at (`x`, `y`) and its app, from the window server's own stacking order, or none outside
/// every app window. App windows share layer 0, below the system's own layers such as the Dock and the menu bar.
#[must_use]
pub fn window_at(x: f64, y: f64) -> Option<Window> {
    let listed = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    // SAFETY: the window list holds one dictionary per window, keyed by strings.
    let windows = unsafe { listed.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    // Take the first visible app window in front-to-back order that holds the point
    let front = windows.iter().find(|window| {
        // SAFETY: the layer key is a constant Core Graphics defines for every process.
        let layer = value(window, unsafe { kCGWindowLayer }).and_then(|l| l.as_i64());
        // SAFETY: the alpha key is a constant Core Graphics defines for every process.
        let alpha = value(window, unsafe { kCGWindowAlpha }).and_then(|a| a.as_f64());
        layer == Some(0)
            && alpha.is_some_and(|a| a > 0.0)
            && bounds(window).is_some_and(|r| holds(r, x, y))
    })?;
    // SAFETY: the owner key is a constant Core Graphics defines for every process.
    let pid = value(&front, unsafe { kCGWindowOwnerPID })?.as_i32()?;
    // SAFETY: the owner name key is a constant Core Graphics defines for every process.
    let owner = front.get(unsafe { kCGWindowOwnerName });
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|app| app.localizedName())
        .map(|name| name.to_string())
        .or_else(|| owner?.downcast_ref::<CFString>().map(ToString::to_string))?;
    let rect = bounds(&front)?;
    Some(Window {
        app,
        frame: Frame {
            x: whole(rect.origin.x),
            y: whole(rect.origin.y),
            width: whole(rect.size.width),
            height: whole(rect.size.height),
        },
    })
}

/// The window's bounds in screen points from the top-left corner.
fn bounds(window: &CFDictionary<CFString, CFType>) -> Option<CGRect> {
    // SAFETY: the bounds key is a constant Core Graphics defines for every process.
    let bounds = window.get(unsafe { kCGWindowBounds })?;
    let bounds = bounds.downcast_ref::<CFDictionary>()?;
    let mut rect = CGRect::default();
    // SAFETY: `rect` is a valid place for the rectangle the bounds dictionary describes.
    let read = unsafe { CGRectMakeWithDictionaryRepresentation(Some(bounds), &raw mut rect) };
    read.then_some(rect)
}

/// Whether `rect` holds the point (`x`, `y`).
fn holds(rect: CGRect, x: f64, y: f64) -> bool {
    (rect.origin.x..rect.origin.x + rect.size.width).contains(&x)
        && (rect.origin.y..rect.origin.y + rect.size.height).contains(&y)
}

/// The number a window dictionary holds under `key`.
fn value(window: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<CFRetained<CFNumber>> {
    window.get(key)?.downcast::<CFNumber>().ok()
}

/// The labelled buttons of every app's windows, including groups, sheets and split groups two levels down.
#[must_use]
pub fn buttons() -> Vec<Button> {
    let mut found = Vec::new();
    let front = frontmost_pid();
    // Gather buttons app by app
    for app in running() {
        let name = app
            .localizedName()
            .map(|n| n.to_string())
            .unwrap_or_default();
        let frontmost = front == Some(app.processIdentifier());
        // Search each of the app's windows
        for window in elements(&element(&app), "AXWindows") {
            collect(&window, 1, &name, frontmost, &mut found);
        }
    }
    found
}

fn collect(parent: &AXUIElement, depth: u32, app: &str, frontmost: bool, found: &mut Vec<Button>) {
    // Look at each child in turn
    for child in elements(parent, "AXChildren") {
        let role = string(&child, "AXRole");
        let label = string(&child, "AXTitle").filter(|l| !l.is_empty());
        // Keep labelled buttons that have a frame, and descend into groups, sheets and split groups
        match (role.as_deref(), label, frame(&child)) {
            (Some("AXButton"), Some(label), Some(frame)) => found.push(Button {
                app: app.to_owned(),
                frontmost,
                label,
                frame,
            }),
            (Some("AXGroup" | "AXSheet" | "AXSplitGroup"), _, _) if depth < BUTTON_DEPTH => {
                collect(&child, depth + 1, app, frontmost, found);
            }
            _ => {}
        }
    }
}

/// The Dock's items by title and frame.
///
/// # Errors
///
/// [`AccessError`] for a Dock that is missing or fails to read.
pub fn dock_items() -> Result<Vec<(String, Frame)>, AccessError> {
    let missing = |what| AccessError { what, code: 0 };
    let failed = |what| {
        move |error: AXError| AccessError {
            what,
            code: error.0,
        }
    };
    let bundle = NSString::from_str("com.apple.dock");
    let dock = NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle)
        .firstObject()
        .ok_or_else(|| missing("the Dock, which is not running"))?;
    let children = list(&*read(&element(&dock), "AXChildren").map_err(failed("the Dock"))?);
    let items = children
        .iter()
        .find(|child| string(child, "AXRole").as_deref() == Some("AXList"))
        .ok_or_else(|| missing("the Dock's list"))?;
    let items = list(&*read(items, "AXChildren").map_err(failed("the Dock's items"))?);
    Ok(items
        .iter()
        .filter_map(|item| Some((string(item, "AXTitle")?, frame(item)?)))
        .collect())
}

/// The elements of an array value.
fn list(value: &CFType) -> Vec<CFRetained<AXUIElement>> {
    let Some(array) = value.downcast_ref::<CFArray>() else {
        return Vec::new();
    };
    // SAFETY: an accessibility array holds Core Foundation objects, each checked as an element below.
    let objects = unsafe { array.cast_unchecked::<CFType>() };
    objects
        .iter()
        .filter_map(|item| item.downcast::<AXUIElement>().ok())
        .collect()
}

/// Whether the running app called `name` shows a window to accessibility.
#[must_use]
pub fn has_window(name: &str) -> bool {
    running_app(name).is_some_and(|app| !elements(&element(&app), "AXWindows").is_empty())
}

/// A running app called `name`, by its name or its bundle's file name.
fn running_app(name: &str) -> Option<Retained<NSRunningApplication>> {
    let bundle = format!("{name}.app");
    running().into_iter().find(|app| {
        app.localizedName().is_some_and(|n| n.to_string() == name)
            || app
                .bundleURL()
                .and_then(|url| url.lastPathComponent())
                .is_some_and(|last| last.to_string() == bundle)
    })
}

/// Brings `name` to the front, starting it from an app folder if needed. True once it, or an app inside its
/// bundle, is frontmost.
#[must_use]
pub fn focus(name: &str) -> bool {
    // Open an installed app that is still closed, and report it as behind
    let Some(app) = running_app(name) else {
        let installed = APP_FOLDERS
            .iter()
            .map(|folder| Path::new(folder).join(format!("{name}.app")))
            .find(|path| path.exists());
        // Open the app from the first folder that holds it
        if let Some(path) = installed {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
                &url,
                &NSWorkspaceOpenConfiguration::configuration(),
                None,
            );
        }
        return false;
    };
    app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    // Set the app frontmost through accessibility, which reaches further than a background tool's activation
    let frontmost = CFString::from_static_str("AXFrontmost");
    // SAFETY: the attribute and the boolean are valid Core Foundation objects for the call's duration.
    let _ = unsafe { element(&app).set_attribute_value(&frontmost, CFBoolean::new(true)) };
    // Report false until an app is frontmost
    let Some(front) =
        frontmost_pid().and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
    else {
        return false;
    };
    let path = |app: &NSRunningApplication| {
        app.bundleURL()
            .and_then(|url| url.URLByStandardizingPath())
            .and_then(|url| url.path())
            .map(|p| p.to_string())
    };
    // Compare bundle paths where apps have them, and processes otherwise
    match (path(&front), path(&app)) {
        (Some(front), Some(wanted)) => front == wanted || front.starts_with(&format!("{wanted}/")),
        _ => front.processIdentifier() == app.processIdentifier(),
    }
}
