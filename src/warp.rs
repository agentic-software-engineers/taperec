//! After effects marked while recording and applied when rendering: time warps, stretches of a capture
//! fast-forwarded, and zooms, plus the ffmpeg graph laying the overlays over the result.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::pace::Pace;
use crate::recorder::{H264, MP4, QUIET};
use crate::tape::{MarkName, Point, Rect, Step};
use crate::version::Version;

/// One warped stretch of the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Where the stretch starts in the capture.
    pub start: Duration,
    /// Where the stretch ends in the capture.
    pub end: Duration,
    /// How long it lasts in the final video.
    pub length: Duration,
}

/// A stretch of the capture under a chapter, timed on the capture's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedChapter {
    /// When the text appears.
    pub start: Duration,
    /// When it goes.
    pub end: Duration,
    /// What it says.
    pub text: String,
}

/// A change of view: from `at` on, the video zooms by `percent` around (`x`, `y`). 100 is the full screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkedZoom {
    /// When the view starts to change, on the capture's clock.
    pub at: Duration,
    /// The centre of the view, in screen pixels.
    pub x: u32,
    /// The centre of the view, in screen pixels.
    pub y: u32,
    /// How far the view zooms in, in percent.
    pub percent: u16,
}

/// A named moment of the recording, on the capture's clock, with the position found for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// The tape's name for it.
    pub name: String,
    /// When it happened.
    pub at: Duration,
    /// Where its target was found, if it had one.
    pub position: Option<Point>,
    /// The window found under that position, if any.
    pub window: Option<Rect>,
}

/// A caption announced while recording, on the capture's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedCaption {
    /// When it was announced.
    pub at: Duration,
    /// What it says.
    pub text: String,
}

/// A shortcut pressed while recording, with its keycaps as the platform labels them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedKeys {
    /// When it was pressed, on the capture's clock.
    pub at: Duration,
    /// One label per keycap, e.g. `["⇧", "⌘", "P"]`.
    pub labels: Vec<String>,
}

/// The size of the screen taperec records, in pixels.
pub(crate) const SCREEN: (u32, u32) = (1920, 1080);
/// How long the view takes to ease from one zoom to the next.
pub(crate) const ZOOM_EASE: Duration = Duration::from_millis(400);
/// How far the material blurs the video, as a Gaussian sigma at a quarter of the screen's size: 16 pixels on
/// the screen.
const MATERIAL_BLUR: u32 = 4;
/// How much the material lifts the blurred video's colour, as iOS materials do.
const MATERIAL_SATURATION: f32 = 1.8;

/// The after effects of one recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    /// The finished warps, in order.
    pub warps: Vec<Span>,
    /// The chapters, in order.
    pub chapters: Vec<MarkedChapter>,
    /// The captions, in order.
    pub captions: Vec<MarkedCaption>,
    /// The changes of view, in order.
    pub zooms: Vec<MarkedZoom>,
    /// The named moments, in order, from `start` to `end`.
    pub moments: Vec<Moment>,
    /// The shortcuts pressed, in order.
    pub keys: Vec<MarkedKeys>,
    /// The sleeps outside warps, in order, each a stretch the tape shows at its own pace.
    pub sleeps: Vec<Stretch>,
}

/// A stretch of the capture, from `start` to `end` on its clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    /// Where it starts.
    pub start: Duration,
    /// Where it ends.
    pub end: Duration,
}

/// Collects warps, chapters, captions, zooms, marks, shortcuts and sleeps as the tape plays.
#[derive(Debug, Default)]
pub struct Timeline {
    open: Option<(Duration, Duration)>,
    text: Option<(Duration, String)>,
    sleeping: Option<Duration>,
    marks: Marks,
}

impl Timeline {
    /// Notes the warp markers among steps, each happening at wall-clock time `at`.
    pub fn mark(&mut self, step: &Step, at: Duration) {
        self.close_sleep(at);
        // Note the steps that shape the timeline
        match step {
            Step::Warp { length } => {
                self.open = Some((at, *length));
            }
            Step::EndWarp => {
                // Close the open warp, which the parser guarantees for every EndWarp
                if let Some((start, length)) = self.open.take() {
                    self.marks.warps.push(Span {
                        start,
                        end: at,
                        length,
                    });
                }
            }
            Step::Chapter(text) => {
                self.close_text(at);
                // Open a chapter for a text with content
                if !text.is_empty() {
                    self.text = Some((at, text.clone()));
                }
            }
            Step::Caption(text) => self.marks.captions.push(MarkedCaption {
                at,
                text: text.clone(),
            }),
            // Keep a sleep outside warps, which the tape shows at its own pace
            Step::Sleep(_) if self.open.is_none() => self.sleeping = Some(at),
            _ => {}
        }
    }

    /// Zooms by `percent` onto `centre` from `at` on, or back to the full screen for `None`.
    pub fn zoom(&mut self, view: Option<(Point, u16)>, at: Duration) {
        let (centre, percent) = view.unwrap_or((
            Point {
                x: SCREEN.0 / 2,
                y: SCREEN.1 / 2,
            },
            100,
        ));
        self.marks.zooms.push(MarkedZoom {
            at,
            x: centre.x,
            y: centre.y,
            percent,
        });
    }

    /// Notes a shortcut pressed `at`, labelled as the platform shows it.
    pub fn key(&mut self, labels: Vec<String>, at: Duration) {
        self.marks.keys.push(MarkedKeys { at, labels });
    }

    /// Names the moment `at`, found at `position` in `window` if it had a target.
    pub fn moment(
        &mut self,
        name: &str,
        at: Duration,
        position: Option<Point>,
        window: Option<Rect>,
    ) {
        self.marks.moments.push(Moment {
            name: name.to_owned(),
            at,
            position,
            window,
        });
    }

    /// The marks, with a chapter still showing at `end` ending there.
    #[must_use]
    pub fn finish(mut self, end: Duration) -> Marks {
        self.close_sleep(end);
        self.close_text(end);
        self.moment(MarkName::END, end, None, None);
        self.marks
    }

    /// Ends the sleep in progress at `at`, where the next step starts.
    fn close_sleep(&mut self, at: Duration) {
        // Record the sleep that just ended
        if let Some(start) = self.sleeping.take() {
            self.marks.sleeps.push(Stretch { start, end: at });
        }
    }

    fn close_text(&mut self, at: Duration) {
        // Close the chapter that is showing
        if let Some((start, text)) = self.text.take() {
            self.marks.chapters.push(MarkedChapter {
                start,
                end: at,
                text,
            });
        }
    }
}

/// What a recording leaves next to its raw capture for rendering: the warps, on the capture's clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineFile {
    /// The format version the timeline is written for.
    pub version: Version,
    /// The raw capture, relative to the timeline file.
    pub video: String,
    /// The warps, in order.
    pub warps: Vec<WarpEntry>,
    /// The chapters, in order.
    #[serde(default)]
    pub chapters: Vec<TextEntry>,
    /// The captions, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captions: Vec<CaptionEntry>,
    /// The frames held still, in order, each one from an edit file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<HoldEntry>,
    /// The changes of view, in order.
    #[serde(default)]
    pub zooms: Vec<ZoomEntry>,
    /// The named moments, in order.
    #[serde(default)]
    pub marks: Vec<MarkEntry>,
    /// The shortcuts pressed, in order.
    #[serde(default)]
    pub keys: Vec<KeyEntry>,
    /// The sleeps outside warps, in order, each played at its own pace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sleeps: Vec<SleepEntry>,
    /// How long explanations hold the video and how still stretches are squeezed, as the tape paces them.
    #[serde(default, skip_serializing_if = "Pace::is_default")]
    pub pace: Pace,
}

/// One sleep in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SleepEntry {
    /// When it started, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub start: Duration,
    /// When it ended, on the same clock.
    #[serde(with = "epoch_seconds")]
    pub end: Duration,
}

/// One caption in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionEntry {
    /// What it says.
    pub text: String,
    /// When it was announced, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub at: Duration,
}

/// One shortcut in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyEntry {
    /// When it was pressed, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub at: Duration,
    /// One label per keycap, as the recording platform shows them.
    pub labels: Vec<String>,
}

/// One named moment in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkEntry {
    /// The tape's name for it.
    pub name: String,
    /// When it happened, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub at: Duration,
    /// Where its target was found, in screen pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<u32>,
    /// Where its target was found, in screen pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<u32>,
    /// The window found under that position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowEntry>,
}

/// A window's frame in a timeline file, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowEntry {
    /// Its left edge.
    pub x: u32,
    /// Its top edge.
    pub y: u32,
    /// Its width.
    pub w: u32,
    /// Its height.
    pub h: u32,
}

/// One change of view in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoomEntry {
    /// When the view starts to change, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub at: Duration,
    /// The centre of the view, in screen pixels.
    pub x: u32,
    /// The centre of the view, in screen pixels.
    pub y: u32,
    /// How far the view zooms in, in percent, with 100 as the full screen.
    pub percent: u16,
}

/// A frame held still in a timeline file: the video stops at `at` for `length`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldEntry {
    /// The moment held, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub at: Duration,
    /// How long it holds, in seconds.
    #[serde(with = "epoch_seconds")]
    pub length: Duration,
}

/// One stretch of a chapter in a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextEntry {
    /// What it says.
    pub text: String,
    /// When the text appears, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub start: Duration,
    /// When it goes, on the same clock.
    #[serde(with = "epoch_seconds")]
    pub end: Duration,
}

/// One warp of a timeline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpEntry {
    /// When it started, in seconds since the Unix epoch, the clock the capture's frames carry.
    #[serde(with = "epoch_seconds")]
    pub start: Duration,
    /// When it ended, on the same clock.
    #[serde(with = "epoch_seconds")]
    pub end: Duration,
    /// How long it lasts in the final video, in seconds.
    #[serde(with = "epoch_seconds")]
    pub length: Duration,
}

/// Durations as seconds with a fraction, e.g. `1792258264.258`.
mod epoch_seconds {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        value: &Duration,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(value.as_secs_f64())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Duration, D::Error> {
        let seconds = f64::deserialize(deserializer)?;
        Duration::try_from_secs_f64(seconds).map_err(serde::de::Error::custom)
    }
}

/// The spans of `warps` within a capture whose first frame carries `capture_start`.
#[must_use]
pub fn spans(warps: &[WarpEntry], capture_start: Duration) -> Vec<Span> {
    warps
        .iter()
        .map(|warp| Span {
            start: warp.start.saturating_sub(capture_start),
            end: warp.end.saturating_sub(capture_start),
            length: warp.length,
        })
        .collect()
}

/// The changes of view within a capture whose first frame carries `capture_start`.
#[must_use]
pub fn zoom_views(zooms: &[ZoomEntry], capture_start: Duration) -> Vec<MarkedZoom> {
    zooms
        .iter()
        .map(|zoom| MarkedZoom {
            at: zoom.at.saturating_sub(capture_start),
            x: zoom.x,
            y: zoom.y,
            percent: zoom.percent,
        })
        .collect()
}

/// A chain making the footage constant-rate, then zooming it through `views`, each eased in over
/// `ZOOM_EASE`. The view stays within the screen.
#[must_use]
pub fn zoom_chain(views: &[MarkedZoom], fps: NonZeroU32) -> String {
    // Add each change's difference from the view before, eased in from its start
    let (mut z, mut cx, mut cy) = (
        "1".to_owned(),
        (SCREEN.0 / 2).to_string(),
        (SCREEN.1 / 2).to_string(),
    );
    let mut before = (i64::from(SCREEN.0 / 2), i64::from(SCREEN.1 / 2), 100_i64);
    // Ease in each change of view
    for view in views {
        let u = format!("clip((it-{})/{},0,1)", seconds(view.at), seconds(ZOOM_EASE));
        let eased = format!("{u}*{u}*(3-2*{u})");
        let now = (
            i64::from(view.x),
            i64::from(view.y),
            i64::from(view.percent),
        );
        let _ = write!(z, "+({})*{eased}", hundredths(now.2 - before.2));
        let _ = write!(cx, "+({})*{eased}", now.0 - before.0);
        let _ = write!(cy, "+({})*{eased}", now.1 - before.1);
        before = now;
    }
    // Feed zoompan one input frame per output frame, as it stamps its frames by count
    format!(
        "fps={fps},zoompan=z='{z}':x='clip({cx}-iw/zoom/2,0,iw-iw/zoom)':y='clip({cy}-ih/zoom/2,0,ih-ih/zoom)':d=1:s={}x{}:fps={fps}",
        SCREEN.0, SCREEN.1
    )
}

/// A difference in percent as a factor with two decimals, e.g. `50` as `0.50` and `-50` as `-0.50`.
fn hundredths(percent: i64) -> String {
    // Keep the sign apart from the digits
    let sign = if percent < 0 { "-" } else { "" };
    let percent = percent.unsigned_abs();
    format!("{sign}{}.{:02}", percent / 100, percent % 100)
}

/// The warps lasting at least `frame` in the capture. Shorter ones play as normal footage.
#[must_use]
pub fn visible(warps: Vec<WarpEntry>, frame: Duration) -> Vec<WarpEntry> {
    warps
        .into_iter()
        .filter(|warp| warp.end.saturating_sub(warp.start) >= frame)
        .collect()
}

/// Why building a warp graph failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Spans overlap, run backwards or are out of order.
    BadSpans,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Describe the failure
        match self {
            Self::BadSpans => write!(f, "warp spans overlap or are out of order"),
        }
    }
}

impl std::error::Error for Error {}

/// How long a stretch really took, in its largest units, e.g. `9 s`, `4 min` or `1 h 12 min`.
#[must_use]
pub fn took(real: Duration) -> String {
    let seconds = real.as_secs();
    // Show the time in its largest units
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) => format!("{seconds} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// How long a shortcut shows after its last press.
pub const KEY_SHOWN: Duration = Duration::from_millis(1500);

/// A frame held still: the video stops at `at`, on the capture's clock from its first frame, for `length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    /// The moment held.
    pub at: Duration,
    /// How long it holds.
    pub length: Duration,
}

/// How the capture's time maps to the video's: warps fast-forwarded and holds stretched in, each hold lasting
/// whole frames so the video and everything placed on it count the same frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timing {
    /// The warped stretches, in order.
    spans: Vec<Span>,
    /// The held frames, in order, each as long as its whole frames.
    holds: Vec<Hold>,
    /// The video's frame rate.
    fps: NonZeroU32,
}

impl Timing {
    /// The timing of `spans` and `holds` in a video of `fps`, each hold lasting the whole frames nearest its
    /// length. A hold shorter than half a frame drops out.
    #[must_use]
    pub fn new(spans: Vec<Span>, holds: Vec<Hold>, fps: NonZeroU32) -> Self {
        let holds = holds
            .into_iter()
            .map(|hold| Hold {
                at: hold.at,
                length: frame_time(frames(hold.length, fps), fps),
            })
            .filter(|hold| !hold.length.is_zero())
            .collect();
        Self { spans, holds, fps }
    }

    /// Where capture time `t` lands in the video: a moment held starts its hold, and later ones follow it.
    #[must_use]
    pub fn output(&self, t: Duration) -> Duration {
        let held: Duration = self
            .holds
            .iter()
            .filter(|hold| hold.at < t)
            .map(|hold| hold.length)
            .sum();
        output_time(t, &self.spans) + held
    }
}

/// Where capture time `t` lands in the video once `spans` are fast-forwarded.
#[must_use]
pub fn output_time(t: Duration, spans: &[Span]) -> Duration {
    let mut removed = Duration::ZERO;
    // Walk the spans up to the one holding `t`
    for span in spans {
        let real = span.end.saturating_sub(span.start);
        let shown = span.length.min(real);
        // Drop the time a span before `t` saves
        if t >= span.end {
            removed += real.saturating_sub(shown);
        } else if t > span.start {
            // Scale the part of the span `t` lies in
            let into = t.saturating_sub(span.start);
            let scaled = into.as_nanos() * shown.as_nanos() / real.as_nanos().max(1);
            let scaled = Duration::from_nanos(u64::try_from(scaled).unwrap_or(u64::MAX));
            return span.start.saturating_sub(removed) + scaled;
        } else {
            // Stop at the first span after `t`
            break;
        }
    }
    t.saturating_sub(removed)
}

/// When the recording ended: its `end` mark, else the latest moment the timeline names.
#[must_use]
pub fn end_of(timeline: &TimelineFile) -> Duration {
    // Take the `end` mark when the recording set one
    if let Some(end) = timeline
        .marks
        .iter()
        .find(|mark| mark.name == MarkName::END)
    {
        return end.at;
    }
    let times = timeline
        .warps
        .iter()
        .map(|warp| warp.end)
        .chain(timeline.chapters.iter().map(|text| text.end))
        .chain(timeline.zooms.iter().map(|zoom| zoom.at))
        .chain(timeline.marks.iter().map(|mark| mark.at))
        .chain(
            timeline
                .keys
                .iter()
                .map(|key| key.at.saturating_add(KEY_SHOWN)),
        );
    times.max().unwrap_or_default()
}

/// A zoom in percent as a factor in its shortest form, e.g. `150` as `1.5` and `200` as `2`.
pub(crate) fn factor(percent: u16) -> String {
    let fraction = format!("{:02}", percent % 100);
    let fraction = fraction.trim_end_matches('0');
    // Write a whole factor as a whole number
    if fraction.is_empty() {
        format!("{}", percent / 100)
    } else {
        // Trim trailing zeros from the fraction
        format!("{}.{fraction}", percent / 100)
    }
}

/// An ffconcat list showing `images[k]` during `spans[k]` and `gap` before, between and after them, so the
/// overlays enter the graph as a single stream. Times are in the video's time, rounded to milliseconds.
#[must_use]
pub fn overlay_list(spans: &[(Duration, Duration)], images: &[String], gap: &str) -> String {
    let millis =
        |t: Duration| Duration::from_millis(u64::try_from(t.as_millis()).unwrap_or(u64::MAX));
    // Writing to a `String` always succeeds
    let mut list = "ffconcat version 1.0\n".to_owned();
    // Track where the list has got to, so an entry that rounds to 0 ms adds 0 ms
    let mut cursor = Duration::ZERO;
    // Show each image during its span, with the gap before it
    for ((from, until), image) in spans.iter().zip(images) {
        let (from, until) = (millis(*from), millis(*until));
        // Fill the time before the span with the gap
        if from > cursor {
            let _ = writeln!(
                list,
                "file {gap}\nduration {}",
                seconds(from.saturating_sub(cursor))
            );
            cursor = from;
        }
        // Show the image for the rest of its span
        if until > cursor {
            let _ = writeln!(
                list,
                "file {image}\nduration {}",
                seconds(until.saturating_sub(cursor))
            );
            cursor = until;
        }
    }
    let _ = writeln!(list, "file {gap}");
    list
}

/// The `-filter_complex` graph applying `timing` to input `0:v`: zooms first, then warps and holds. With
/// `layers`, the overlays follow in the video's own time: a blurred, saturated copy of the video shows through
/// the mask from input `2:v`, for focus and the platters' material, and the paint from input `1:v` lies on top.
///
/// # Errors
///
/// [`Error::BadSpans`] for overlapping or unordered spans, or a hold within a warp.
pub fn filter_graph(timing: &Timing, zooms: &[MarkedZoom], layers: bool) -> Result<String, Error> {
    let fps = timing.fps;
    // Lay out segments in output order, warps and holds by where they sit in the capture
    let mut segments: Vec<String> = Vec::new();
    let mut cursor = Duration::ZERO;
    let mut holds = timing.holds.iter().peekable();
    // Cut the capture around each warp
    for span in &timing.spans {
        // Reject spans out of order or running backwards
        if span.start < cursor || span.end <= span.start {
            return Err(Error::BadSpans);
        }
        // Hold each frame that comes before the warp
        while let Some(hold) = holds.next_if(|hold| hold.at <= span.start) {
            push_hold(&mut segments, &mut cursor, hold, fps);
        }
        // Reject a hold within the warp
        if holds.peek().is_some_and(|hold| hold.at < span.end) {
            return Err(Error::BadSpans);
        }
        // Play the stretch before the warp at real speed
        if span.start > cursor {
            segments.push(normal(cursor, Some(span.start)));
        }
        segments.push(warped(span));
        cursor = span.end;
    }
    // Hold the frames after the last warp
    for hold in holds {
        push_hold(&mut segments, &mut cursor, hold, fps);
    }
    segments.push(normal(cursor, None));

    let count = segments.len();
    // Writing to a `String` always succeeds
    let mut graph = String::new();
    let mut source = "0:v".to_owned();
    // Zoom first, which also makes the footage constant-rate
    if !zooms.is_empty() {
        let _ = write!(graph, "[0:v]{}[z];", zoom_chain(zooms, fps));
        "z".clone_into(&mut source);
    } else if !timing.holds.is_empty() {
        // Make the footage constant-rate so a held frame has a frame to hold
        let _ = write!(graph, "[0:v]fps={fps}[f];");
        "f".clone_into(&mut source);
    }
    let _ = write!(graph, "[{source}]split={count}");
    // Name a copy of the source for each segment
    for i in 0..count {
        let _ = write!(graph, "[i{i}]");
    }
    graph.push(';');
    // Run each segment on its own copy
    for (i, chain) in segments.iter().enumerate() {
        let _ = write!(graph, "[i{i}]{chain}[v{i}];");
    }
    // Join the segments in order
    for i in 0..count {
        let _ = write!(graph, "[v{i}]");
    }
    let _ = write!(graph, "concat=n={count}:v=1:a=0,fps={fps}");
    // Lay the material and the paint over the video
    if layers {
        let (width, height) = SCREEN;
        let _ = write!(
            graph,
            "[c];[c]split[s][b];[b]scale={}:{},gblur=sigma={MATERIAL_BLUR},hue=s={MATERIAL_SATURATION},\
             scale={width}:{height},format=yuva420p[bl];[bl][2:v]alphamerge[m];[s][m]overlay[x];[x][1:v]overlay",
            width / 4,
            height / 4,
        );
    }
    graph.push_str("[out]");
    Ok(graph)
}

/// Adds the normal stretch up to `hold`, then its frame held still for `hold.length`, whole frames as [`Timing`]
/// keeps them: the frame itself and its clones. The capture goes on from there.
fn push_hold(segments: &mut Vec<String>, cursor: &mut Duration, hold: &Hold, fps: NonZeroU32) {
    // Play the stretch up to the hold at real speed
    if hold.at > *cursor {
        segments.push(normal(*cursor, Some(hold.at)));
        *cursor = hold.at;
    }
    let two_frames = Duration::from_secs(2) / fps.get();
    let clones = frames(hold.length, fps).saturating_sub(1);
    segments.push(format!(
        "trim=start={}:end={},setpts=PTS-STARTPTS,trim=end_frame=1,tpad=stop_mode=clone:stop={clones}",
        seconds(hold.at),
        seconds(hold.at + two_frames),
    ));
}

/// The whole frames `length` lasts at `fps`, to the nearest frame.
fn frames(length: Duration, fps: NonZeroU32) -> u128 {
    const NANOS: u128 = 1_000_000_000;
    (length.as_nanos() * u128::from(fps.get()) + NANOS / 2) / NANOS
}

/// How long `count` frames last at `fps`.
fn frame_time(count: u128, fps: NonZeroU32) -> Duration {
    let nanos = count * 1_000_000_000 / u128::from(fps.get());
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

/// A segment played at real speed. `end: None` runs to the end of the capture.
fn normal(start: Duration, end: Option<Duration>) -> String {
    let end = end
        .map(|e| format!(":end={}", seconds(e)))
        .unwrap_or_default();
    format!("trim=start={}{end},setpts=PTS-STARTPTS", seconds(start))
}

/// A segment sped up to `span.length` when it really took longer.
fn warped(span: &Span) -> String {
    let real = span.end.saturating_sub(span.start);
    // Speed the segment up when it really took longer
    let speed = if real > span.length {
        format!(
            "(PTS-STARTPTS)*{}/{}",
            span.length.as_millis(),
            real.as_millis()
        )
    } else {
        // Play it at real speed
        "PTS-STARTPTS".to_owned()
    };
    format!(
        "trim=start={}:end={},setpts={speed}",
        seconds(span.start),
        seconds(span.end)
    )
}

/// Seconds with millisecond precision, e.g. `2.500`.
fn seconds(duration: Duration) -> String {
    let millis = duration.as_millis();
    format!("{}.{:03}", millis / 1000, millis % 1000)
}

/// The ffconcat lists of the overlays' two layers: the paint and the mask.
#[derive(Debug, Clone, Copy)]
pub struct LayerLists<'a> {
    /// The paint's list.
    pub paint: &'a Path,
    /// The mask's list.
    pub mask: &'a Path,
}

/// ffmpeg arguments rendering `capture`, and the overlays' layers if any, through `graph` into `out`.
#[must_use]
pub fn render_args(
    capture: &Path,
    layers: Option<LayerLists<'_>>,
    graph: &str,
    out: &Path,
) -> Vec<OsString> {
    let capture = [OsString::from("-i"), capture.as_os_str().to_owned()];
    let overlay = layers
        .into_iter()
        .flat_map(|lists| [lists.paint, lists.mask])
        .flat_map(|list| {
            ["-f", "concat", "-i"]
                .map(OsString::from)
                .into_iter()
                .chain([list.as_os_str().to_owned()])
        });
    let inputs = capture.into_iter().chain(overlay);
    QUIET
        .map(OsString::from)
        .into_iter()
        .chain(inputs)
        .chain(["-filter_complex", graph, "-map", "[out]"].map(OsString::from))
        .chain(H264.map(OsString::from))
        .chain(MP4.map(OsString::from))
        .chain([out.as_os_str().to_owned()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{CAPTION, CAPTURE, CHAPTER, OUTPUT};

    /// A duration of `s` seconds.
    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// A span from `start` to `end` that plays in `length`, all in seconds.
    fn span(start: u64, end: u64, length: u64) -> Span {
        Span {
            start: secs(start),
            end: secs(end),
            length: secs(length),
        }
    }

    /// Timing with `spans` and no holds.
    fn timing(spans: &[Span]) -> Timing {
        Timing::new(spans.to_vec(), Vec::new(), NonZeroU32::new(30).unwrap())
    }

    /// The filter graph of `spans` alone at 30 fps.
    fn graph(spans: &[Span]) -> Result<String, Error> {
        filter_graph(&timing(spans), &[], false)
    }

    // A sleep outside warps lasts until the next step starts, and a sleep within a warp plays as the warp.
    #[test]
    fn timeline_keeps_sleeps_outside_warps() {
        let tape = crate::tape::parse(&format!(
            "version: 1\noutput: {OUTPUT}\nsteps:\n  - sleep: 2s\n  - warp: {{ length: 1s, steps: [sleep: 5s] }}\n  - sleep: 3s\n"
        ))
        .unwrap();
        let mut timeline = Timeline::default();
        // Mark each step at its own second
        for (step, at) in tape.steps.iter().zip([10, 12, 12, 17, 17]) {
            timeline.mark(step, secs(at));
        }

        let sleeps = timeline.finish(secs(20)).sleeps;

        assert_eq!(
            sleeps,
            [
                Stretch {
                    start: secs(10),
                    end: secs(12),
                },
                Stretch {
                    start: secs(17),
                    end: secs(20),
                },
            ]
        );
    }

    // A warp spans from its start marker to the step after its last one.
    #[test]
    fn timeline_times_warps_between_markers() {
        let tape =
            crate::tape::parse(
            &format!("version: 1\noutput: {OUTPUT}\nsteps:\n  - warp: {{ length: 5s, steps: [sleep: 1s] }}\n  - sleep: 1s\n"),
        )
                .unwrap();
        let mut timeline = Timeline::default();
        // Mark each step at its own second
        for (step, at) in tape.steps.iter().zip([2, 3, 600, 601]) {
            timeline.mark(step, secs(at));
        }

        let warps = timeline.finish(secs(700)).warps;

        assert_eq!(
            warps,
            [Span {
                start: secs(2),
                end: secs(600),
                length: secs(5),
            }]
        );
    }

    /// A warp entry from `start` to `end` that plays in one second.
    fn entry(start: Duration, end: Duration) -> WarpEntry {
        WarpEntry {
            start,
            end,
            length: secs(1),
        }
    }

    /// A wall-clock instant, seconds since the Unix epoch.
    fn epoch(seconds: u64) -> Duration {
        secs(1_792_258_264 + seconds)
    }

    // Spans sit where the capture clock places them.
    #[test]
    fn spans_sit_where_the_capture_clock_says() {
        let ms = Duration::from_millis;
        // Start the capture's first frame 0.4 s after the tape
        let start = epoch(0) + ms(400);

        let placed = spans(
            &[entry(epoch(5), epoch(30)), entry(epoch(40), epoch(50))],
            start,
        );

        assert_eq!(
            placed,
            [
                Span {
                    start: ms(4600),
                    end: ms(29_600),
                    length: secs(1)
                },
                Span {
                    start: ms(39_600),
                    end: ms(49_600),
                    length: secs(1)
                },
            ]
        );
    }

    // A stalled capture keeps later warps at their own time.
    #[test]
    fn a_stalled_capture_keeps_later_warps_in_place() {
        // Stall the frames for minutes mid-way and keep a later warp at its own time
        let warps = [entry(epoch(600), epoch(3000))];

        let placed = spans(&warps, epoch(0));

        assert_eq!(placed[0].start, secs(600));
    }

    // Spans begin at the capture start at the earliest.
    #[test]
    fn spans_saturate_at_the_capture_start() {
        let placed = spans(&[entry(epoch(0), epoch(3))], epoch(1));

        assert_eq!(
            placed,
            [Span {
                start: secs(0),
                end: secs(2),
                length: secs(1)
            }]
        );
    }

    // A warp at least one frame long stays in the video.
    #[test]
    fn keeps_warps_at_least_a_frame_long() {
        let ms = Duration::from_millis;
        let frame = ms(33);

        let kept = visible(vec![entry(ms(100), ms(200))], frame);

        assert_eq!(kept, [entry(ms(100), ms(200))]);
    }

    // A warp shorter than one frame drops out of the video.
    #[test]
    fn drops_warps_shorter_than_a_frame() {
        let ms = Duration::from_millis;
        let frame = ms(33);

        let kept = visible(vec![entry(ms(100), ms(110))], frame);

        assert_eq!(kept, []);
    }

    /// A timeline file with one entry of every kind and a pace of its own.
    fn full_timeline() -> TimelineFile {
        TimelineFile {
            version: crate::version::Version::CURRENT,
            video: "smoke.raw.mov".into(),
            warps: vec![WarpEntry {
                start: epoch(10) + Duration::from_millis(250),
                end: epoch(2100),
                length: secs(5),
            }],
            chapters: vec![TextEntry {
                text: CHAPTER.into(),
                start: epoch(5),
                end: epoch(2200),
            }],
            captions: vec![CaptionEntry {
                text: CAPTION.into(),
                at: epoch(6),
            }],
            holds: vec![HoldEntry {
                at: epoch(7),
                length: secs(3),
            }],
            zooms: vec![ZoomEntry {
                at: epoch(30),
                x: 400,
                y: 300,
                percent: 150,
            }],
            marks: vec![
                MarkEntry {
                    name: "start".into(),
                    at: epoch(1),
                    x: None,
                    y: None,
                    window: None,
                },
                MarkEntry {
                    name: "results".into(),
                    at: epoch(40),
                    x: Some(400),
                    y: Some(300),
                    window: Some(WindowEntry {
                        x: 100,
                        y: 120,
                        w: 800,
                        h: 600,
                    }),
                },
            ],
            keys: vec![KeyEntry {
                at: epoch(41),
                labels: vec!["⇧".into(), "⌘".into(), "P".into()],
            }],
            sleeps: vec![SleepEntry {
                start: epoch(50),
                end: epoch(68),
            }],
            pace: Pace {
                title: Duration::from_millis(1500),
                ..Pace::default()
            },
        }
    }

    // Timeline files round-trip through YAML.
    #[test]
    fn timeline_files_round_trip_through_yaml() {
        let file = full_timeline();
        let yaml = serde_saphyr::to_string(&file).unwrap();

        let read = serde_saphyr::from_str::<TimelineFile>(&yaml).unwrap();

        assert_eq!(read, file, "{yaml}");
    }

    // Timeline files write their pace's durations in seconds.
    #[test]
    fn timeline_files_write_the_pace_in_seconds() {
        let file = full_timeline();

        let yaml = serde_saphyr::to_string(&file).unwrap();

        assert!(yaml.contains("title: 1.5s"), "{yaml}");
    }

    // Timeline files leave out a pace that keeps the default.
    #[test]
    fn timeline_files_leave_out_the_default_pace() {
        let yaml = serde_saphyr::to_string(&ending_timeline()).unwrap();

        assert!(!yaml.contains("pace"), "{yaml}");
    }

    // Timeline files read a pace they leave out as the default.
    #[test]
    fn timeline_files_read_a_left_out_pace_as_the_default() {
        let yaml = serde_saphyr::to_string(&ending_timeline()).unwrap();

        let read = serde_saphyr::from_str::<TimelineFile>(&yaml).unwrap();

        assert_eq!(read.pace, Pace::default());
    }

    // Timeline files may leave out empty lists.
    #[test]
    fn timeline_files_may_leave_out_empty_lists() {
        let file =
            serde_saphyr::from_str::<TimelineFile>("version: 1\nvideo: a.raw.mkv\nwarps: []\n")
                .unwrap();

        assert_eq!(
            (file.chapters, file.zooms, file.marks),
            (vec![], vec![], vec![])
        );
    }

    // Timeline files name the current version.
    #[test]
    fn timeline_files_name_the_current_version() {
        // Refuse a file that leaves out the version and one that names another
        for yaml in [
            "video: a.raw.mkv\nwarps: []\n",
            "version: 2\nvideo: a.raw.mkv\nwarps: []\n",
        ] {
            let read = serde_saphyr::from_str::<TimelineFile>(yaml);

            assert!(read.is_err(), "{yaml}");
        }
    }

    // A chapter shows until the next one or the end, and an empty title ends it.
    #[test]
    fn timeline_times_chapters_until_the_next_or_the_end() {
        let tape = crate::tape::parse(
            &format!("version: 1\noutput: {OUTPUT}\nsteps:\n  - chapter: one\n  - sleep: 1s\n  - chapter: two\n  - chapter: \"\"\n  - chapter: three\n"),
        )
        .unwrap();
        let mut timeline = Timeline::default();
        // Mark each step at its own second
        for (step, at) in tape.steps.iter().zip([1, 2, 5, 9, 12]) {
            timeline.mark(step, secs(at));
        }
        let shown = |start, end, text: &str| MarkedChapter {
            start: secs(start),
            end: secs(end),
            text: text.into(),
        };

        let chapters = timeline.finish(secs(20)).chapters;

        assert_eq!(
            chapters,
            [
                shown(1, 5, "one"),
                shown(5, 9, "two"),
                shown(12, 20, "three")
            ]
        );
    }

    /// The material and the paint over the joined video: a blurred, saturated copy through the mask, then the
    /// paint on top.
    const LAYERS: &str = "[c];[c]split[s][b];[b]scale=480:270,gblur=sigma=4,hue=s=1.8,\
                          scale=1920:1080,format=yuva420p[bl];[bl][2:v]alphamerge[m];[s][m]overlay[x];\
                          [x][1:v]overlay[out]";

    // The overlays' layers lie over the warped video.
    #[test]
    fn the_layers_lie_over_the_warped_video() {
        let g = filter_graph(&timing(&[span(2, 602, 5)]), &[], true).unwrap();

        assert!(g.starts_with("[0:v]split=3[i0][i1][i2];"), "{g}");
        assert!(
            g.ends_with(&format!("concat=n=3:v=1:a=0,fps=30{LAYERS}")),
            "{g}"
        );
    }

    /// Spans that play 10 s to 70 s in 6 s and keep 80 s to 81 s, shorter than its length, at real speed.
    fn output_spans() -> [Span; 2] {
        [span(10, 70, 6), span(80, 81, 5)]
    }

    // Output time follows each warp.
    #[test]
    fn output_time_follows_each_warp() {
        let spans = output_spans();
        let cases = [
            (secs(5), secs(5)),
            (secs(10), secs(10)),
            (secs(40), secs(13)),
            (secs(70), secs(16)),
            (secs(75), secs(21)),
            (secs(90), secs(36)),
        ];

        // Map each capture instant to its output time
        for (capture, expected) in cases {
            let output = output_time(capture, &spans);

            assert_eq!(output, expected, "{capture:?}");
        }
    }

    // A warp shorter than its length plays at real speed in output time.
    #[test]
    fn output_time_keeps_short_warps_at_real_speed() {
        let ms = Duration::from_millis;
        let spans = output_spans();

        let output = output_time(ms(80_500), &spans);

        assert_eq!(output, ms(26_500));
    }

    /// A zoom onto `x`, `y` at `percent` from second `at` on.
    fn view(at: u64, x: u32, y: u32, percent: u16) -> MarkedZoom {
        MarkedZoom {
            at: secs(at),
            x,
            y,
            percent,
        }
    }

    // A zoom eases in around its centre and keeps the view on screen.
    #[test]
    fn a_zoom_eases_in_around_its_centre_and_stays_on_screen() {
        let ease = "clip((it-2.000)/0.400,0,1)*clip((it-2.000)/0.400,0,1)*(3-2*clip((it-2.000)/0.400,0,1))";

        let chain = zoom_chain(&[view(2, 400, 300, 150)], NonZeroU32::new(30).unwrap());

        assert_eq!(
            chain,
            format!(
                "fps=30,zoompan=z='1+(0.50)*{ease}':\
                 x='clip(960+(-560)*{ease}-iw/zoom/2,0,iw-iw/zoom)':\
                 y='clip(540+(-240)*{ease}-ih/zoom/2,0,ih-ih/zoom)':\
                 d=1:s=1920x1080:fps=30"
            )
        );
    }

    // Each change of view adds its difference from the view before.
    #[test]
    fn each_change_of_view_adds_its_difference_from_the_one_before() {
        let chain = zoom_chain(
            &[
                view(2, 400, 300, 150),
                view(5, 1000, 300, 200),
                view(9, 960, 540, 100),
            ],
            NonZeroU32::new(30).unwrap(),
        );

        // Zoom in to 1.5×, across at 2× and back out to the full screen
        assert!(chain.contains("z='1+(0.50)*"), "{chain}");
        assert!(chain.contains("+(0.50)*clip((it-5.000)"), "{chain}");
        assert!(chain.contains("+(-1.00)*clip((it-9.000)"), "{chain}");
        assert!(chain.contains("+(600)*clip((it-5.000)"), "{chain}");
        assert!(chain.contains("+(-40)*clip((it-9.000)"), "{chain}");
    }

    // The zoom comes first, then the warps, then the overlays.
    #[test]
    fn zoom_goes_first_then_warps_then_overlays() {
        let g = filter_graph(&timing(&[span(2, 602, 5)]), &[view(1, 960, 540, 150)], true).unwrap();

        assert!(g.starts_with("[0:v]fps=30,zoompan="), "{g}");
        assert!(g.contains("[z]split=3[i0][i1][i2];"), "{g}");
        assert!(g.ends_with(LAYERS), "{g}");
    }

    // Overlays render on their own, with the video at real speed throughout.
    #[test]
    fn overlays_alone_need_no_warp() {
        let g = filter_graph(&timing(&[]), &[], true).unwrap();

        assert_eq!(
            g,
            format!(
                "[0:v]split=1[i0];[i0]trim=start=0.000,setpts=PTS-STARTPTS[v0];\
                 [v0]concat=n=1:v=1:a=0,fps=30{LAYERS}"
            )
        );
    }

    // Timeline files accept only known fields.
    #[test]
    fn timeline_files_reject_unknown_fields() {
        let base = "version: 1\nvideo: a.raw.mov\nwarps:\n  - { start: 1, end: 2, length: 1";

        let read = serde_saphyr::from_str::<TimelineFile>(&format!("{base}, extra: 1 }}\n"));

        assert!(read.is_err());
    }

    // Timeline files accept times from zero on.
    #[test]
    fn timeline_files_reject_negative_times() {
        let negative =
            "version: 1\nvideo: a.raw.mov\nwarps:\n  - { start: -1, end: 2, length: 1 }\n";

        let read = serde_saphyr::from_str::<TimelineFile>(negative);

        assert!(read.is_err());
    }

    // The real time a stretch took reads in its largest units.
    #[test]
    fn real_time_reads_in_its_largest_units() {
        let cases = [
            (secs(14 * 60 + 20), "14 min"),
            (secs(45), "45 s"),
            (secs(65 * 60), "1 h 5 min"),
        ];

        // Read each stretch's real time
        for (real, expected) in cases {
            let read = took(real);

            assert_eq!(read, expected, "{real:?}");
        }
    }

    // A middle stretch plays fast between two stretches at real speed.
    #[test]
    fn warps_a_middle_stretch() {
        let g = graph(&[span(2, 602, 5)]).unwrap();

        assert_eq!(
            g,
            "[0:v]split=3[i0][i1][i2];\
             [i0]trim=start=0.000:end=2.000,setpts=PTS-STARTPTS[v0];\
             [i1]trim=start=2.000:end=602.000,setpts=(PTS-STARTPTS)*5000/600000[v1];\
             [i2]trim=start=602.000,setpts=PTS-STARTPTS[v2];\
             [v0][v1][v2]concat=n=3:v=1:a=0,fps=30[out]"
        );
    }

    // Back-to-back warps join directly, one after the other.
    #[test]
    fn back_to_back_warps_need_no_normal_segment_between() {
        let g = graph(&[span(0, 10, 2), span(10, 20, 2)]).unwrap();

        assert!(
            g.starts_with("[0:v]split=3[i0][i1][i2];[i0]trim=start=0.000:end=10.000,"),
            "{g}"
        );
        assert!(
            g.ends_with("[v0][v1][v2]concat=n=3:v=1:a=0,fps=30[out]"),
            "{g}"
        );
    }

    // A warp shorter than its length plays at real speed.
    #[test]
    fn short_warps_keep_real_speed() {
        let g = graph(&[span(1, 3, 5)]).unwrap();

        assert!(
            g.contains("[i1]trim=start=1.000:end=3.000,setpts=PTS-STARTPTS[v1];"),
            "{g}"
        );
    }

    // Spans run forward.
    #[test]
    fn rejects_backward_spans() {
        let g = graph(&[span(5, 4, 1)]);

        assert_eq!(g, Err(Error::BadSpans));
    }

    // Spans stay apart.
    #[test]
    fn rejects_overlapping_spans() {
        let g = graph(&[span(0, 10, 1), span(5, 20, 1)]);

        assert_eq!(g, Err(Error::BadSpans));
    }

    /// A key entry at second `at` that shows `label`.
    fn keys(at: u64, label: &str) -> KeyEntry {
        KeyEntry {
            at: secs(at),
            labels: vec![label.into()],
        }
    }

    /// A timeline ending at 100 s.
    fn ending_timeline() -> TimelineFile {
        TimelineFile {
            version: crate::version::Version::CURRENT,
            video: CAPTURE.into(),
            warps: Vec::new(),
            chapters: Vec::new(),
            captions: Vec::new(),
            holds: Vec::new(),
            zooms: Vec::new(),
            marks: vec![MarkEntry {
                name: "end".into(),
                at: secs(100),
                x: None,
                y: None,
                window: None,
            }],
            keys: Vec::new(),
            sleeps: Vec::new(),
            pace: Pace::default(),
        }
    }

    // Zoom factors read in their shortest form.
    #[test]
    fn zoom_factors_drop_trailing_zeros() {
        let cases = [(150, "1.5"), (175, "1.75"), (200, "2"), (305, "3.05")];

        // Read each percentage as its shortest factor
        for (percent, expected) in cases {
            let read = factor(percent);

            assert_eq!(read, expected, "{percent}");
        }
    }

    // The overlay list fills gaps with the empty image and ends on it.
    #[test]
    fn the_overlay_list_fills_gaps_and_ends_on_one() {
        let ms = Duration::from_millis;

        let list = overlay_list(
            &[
                (ms(1500), ms(4000)),
                (ms(4000), ms(9250)),
                (ms(12_000), ms(13_000)),
            ],
            &["bar0.png".into(), "bar1.png".into(), "bar2.png".into()],
            "gap.png",
        );

        assert_eq!(
            list,
            "ffconcat version 1.0\n\
             file gap.png\nduration 1.500\n\
             file bar0.png\nduration 2.500\n\
             file bar1.png\nduration 5.250\n\
             file gap.png\nduration 2.750\n\
             file bar2.png\nduration 1.000\n\
             file gap.png\n"
        );
    }

    // An overlay that rounds to 0 ms keeps the rest in place.
    #[test]
    fn an_overlay_rounding_to_nothing_keeps_the_rest_in_place() {
        let ms = Duration::from_millis;
        let start = ms(4842);

        let list = overlay_list(
            &[
                (start, start + Duration::from_micros(1)),
                (start + Duration::from_micros(1), ms(6842)),
            ],
            &["bar0.png".into(), "card0.png".into()],
            "gap.png",
        );

        assert_eq!(
            list,
            "ffconcat version 1.0\n\
             file gap.png\nduration 4.842\n\
             file card0.png\nduration 2.000\n\
             file gap.png\n"
        );
    }

    // The end is the end mark.
    #[test]
    fn the_end_is_the_end_mark() {
        let file = ending_timeline();

        let end = end_of(&file);

        assert_eq!(end, secs(100));
    }

    // The end is otherwise the latest moment the timeline holds.
    #[test]
    fn the_end_is_otherwise_the_latest_moment() {
        let mut file = ending_timeline();
        file.marks.clear();
        file.keys = vec![keys(70, "a")];

        let end = end_of(&file);

        assert_eq!(end, Duration::from_millis(71_500));
    }

    /// Timing with a warp from 20 s to 80 s and holds at 10 s and 90 s.
    fn held() -> Timing {
        let ms = Duration::from_millis;
        Timing::new(
            vec![span(20, 80, 5)],
            vec![
                Hold {
                    at: secs(10),
                    length: secs(3),
                },
                Hold {
                    at: secs(90),
                    length: ms(1500),
                },
            ],
            NonZeroU32::new(30).unwrap(),
        )
    }

    // A hold freezes one frame between stretches at real speed for exactly its length.
    #[test]
    fn a_hold_freezes_one_frame_between_normal_stretches() {
        let holds = held();

        let g = filter_graph(&holds, &[], false).unwrap();

        assert!(g.starts_with("[0:v]fps=30[f];[f]split=7"), "{g}");
        assert!(
            g.contains(
                "[i0]trim=start=0.000:end=10.000,setpts=PTS-STARTPTS[v0];\
                 [i1]trim=start=10.000:end=10.066,setpts=PTS-STARTPTS,trim=end_frame=1,\
                 tpad=stop_mode=clone:stop=89[v1];\
                 [i2]trim=start=10.000:end=20.000,"
            ),
            "{g}"
        );
        assert!(g.contains("stop=44[v5]"), "{g}");
    }

    // A hold shifts later output time by its length.
    #[test]
    fn a_hold_shifts_later_output_time_by_its_length() {
        let ms = Duration::from_millis;
        let holds = held();

        let outputs = [secs(10), secs(15), secs(100)].map(|t| holds.output(t));

        assert_eq!(outputs[0], secs(10));
        assert_eq!(outputs[1], secs(18));
        assert_eq!(outputs[2], secs(100 - 55 + 3) + ms(1500));
    }

    /// Timing with one hold at 10 s lasting `length`.
    fn one_hold(length: Duration) -> Timing {
        let hold = Hold {
            at: secs(10),
            length,
        };
        Timing::new(Vec::new(), vec![hold], NonZeroU32::new(30).unwrap())
    }

    // A hold of a fractional frame count lasts its nearest whole frames in the video.
    #[test]
    fn a_hold_lasts_its_nearest_whole_frames_in_the_video() {
        let timing = one_hold(Duration::from_millis(1750));

        let g = filter_graph(&timing, &[], false).unwrap();

        assert!(g.contains("tpad=stop_mode=clone:stop=52[v1]"), "{g}");
    }

    // A hold of a fractional frame count lasts its nearest whole frames in its timing.
    #[test]
    fn a_hold_lasts_its_nearest_whole_frames_in_its_timing() {
        let timing = one_hold(Duration::from_millis(1750));

        let output = timing.output(secs(11));

        assert_eq!(output, secs(11) + Duration::from_secs(53) / 30);
    }

    // A hold under half a frame drops out of the video.
    #[test]
    fn a_hold_under_half_a_frame_drops_out_of_the_video() {
        let timing = one_hold(Duration::from_millis(10));

        let g = filter_graph(&timing, &[], false).unwrap();

        assert!(!g.contains("tpad"), "{g}");
    }

    // A hold under half a frame drops out of its timing.
    #[test]
    fn a_hold_under_half_a_frame_drops_out_of_its_timing() {
        let timing = one_hold(Duration::from_millis(10));

        let output = timing.output(secs(11));

        assert_eq!(output, secs(11));
    }

    // A hold sits outside every warp.
    #[test]
    fn a_hold_within_a_warp_is_refused() {
        let inside = Timing::new(
            vec![span(20, 80, 5)],
            vec![Hold {
                at: secs(30),
                length: secs(1),
            }],
            NonZeroU32::new(30).unwrap(),
        );

        let g = filter_graph(&inside, &[], false);

        assert_eq!(g, Err(Error::BadSpans));
    }

    // The render encodes with the capture settings.
    #[test]
    fn renders_with_the_capture_settings() {
        let args: Vec<String> = render_args(
            Path::new("/o/.x.capture.mp4"),
            Some(LayerLists {
                paint: Path::new("/o/paint.ffconcat"),
                mask: Path::new("/o/mask.ffconcat"),
            }),
            "G",
            Path::new("/o/x.mp4"),
        )
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        #[rustfmt::skip]
        let expected = [
            "-hide_banner", "-loglevel", "error", "-y",
            "-i", "/o/.x.capture.mp4",
            "-f", "concat", "-i", "/o/paint.ffconcat", "-f", "concat", "-i", "/o/mask.ffconcat",
            "-filter_complex", "G", "-map", "[out]",
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
            "-movflags", "+faststart",
            "/o/x.mp4",
        ];
        assert_eq!(args, expected);
    }
}
