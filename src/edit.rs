//! Edit files: chapters, captions, speed-ups, zooms and holds placed on tracks against a recording's marks,
//! applied when rendering.
//!
//! ```yaml
//! version: 1
//! tracks:
//!   chapter:
//!     - { text: Part 1 · Setup, from: start, until: end }
//!   caption:
//!     - { text: Run the query, at: query }
//!   speed:
//!     - { length: 5s, from: install + 3s, until: installed }
//!   zoom:
//!     - { at: results, scale: 1.75, from: query - 0.5s, duration: 6s }
//!   hold:
//!     - { at: results + 1s, duration: 3s }
//! ```
//!
//! Items in a track may overlap: a later item lies on top of an earlier one, as stacked layers do. Speed-ups
//! are the exception and lie side by side, as fast-forwards play one at a time. The tape's own `chapter`,
//! `caption`, `warp` and `zoom` steps form the bottom layer.

use std::borrow::Cow;
use std::time::Duration;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::Deserialize;

use crate::pace::Pace;
use crate::tape::{
    self, de_duration, de_opt_duration, without_defaults, DocPoint, DurationSchema, MarkName, Name,
    ParseError, Step, Tape, Text, Where, ZoomScale,
};
use crate::version::Version;
use crate::warp::{
    CaptionEntry, HoldEntry, MarkEntry, TextEntry, TimelineFile, WarpEntry, WindowEntry, ZoomEntry,
    SCREEN,
};

/// An edit file: items on tracks, each placed against the recording's marks.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(transform = without_defaults)]
#[serde(deny_unknown_fields)]
#[schemars(title = "taperec edit")]
pub struct Edit {
    /// The format version the edit file is written for: `1`.
    #[expect(
        dead_code,
        reason = "one version exists, so reading it is the whole check"
    )]
    version: Version,
    /// How long explanations hold the video and how still stretches are squeezed, in place of the tape's `pace`.
    #[serde(default)]
    #[schemars(with = "Pace")]
    pace: Option<Pace>,
    /// The tracks. Within one, a later item lies on top of an earlier one.
    #[serde(default)]
    tracks: Tracks,
}

impl Edit {
    /// How the video paces itself, if the edit file names it.
    #[must_use]
    pub fn pace(&self) -> Option<Pace> {
        self.pace
    }
}

/// The tracks of an edit.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Tracks {
    /// Where we are: each new chapter is announced in focus, then shown at the bottom left. `""` hides what
    /// lies beneath.
    #[serde(default)]
    chapter: Vec<TextItem>,
    /// What comes next, each announced in focus while the video holds.
    #[serde(default)]
    caption: Vec<CaptionItem>,
    /// Stretches fast-forwarded, marked by an icon and their real time. Each ends before the next begins.
    #[serde(default)]
    speed: Vec<SpeedItem>,
    /// Zooms onto a point, a mark's position or the window under a mark.
    #[serde(default)]
    zoom: Vec<ZoomItem>,
    /// Frames held still for reading time, placed between speed-ups.
    #[serde(default)]
    hold: Vec<HoldItem>,
}

/// The video held still at a moment for a while.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HoldItem {
    /// The moment held.
    at: TimeRef,
    /// How long it holds.
    #[serde(deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    duration: Duration,
}

/// What comes next, announced at a moment while the video holds.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CaptionItem {
    /// What it says, e.g. `Open the settings`.
    text: Name,
    /// The moment it is announced.
    at: TimeRef,
}

/// A chapter shown from `from` until `until`, or for `duration`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(transform = without_defaults)]
#[serde(deny_unknown_fields)]
#[schemars(extend("oneOf" = [{ "required": ["until"] }, { "required": ["duration"] }]))]
struct TextItem {
    /// What it says. `""` hides the texts beneath.
    text: Text,
    /// When it starts.
    from: TimeRef,
    /// When it ends.
    #[serde(default)]
    until: Option<TimeRef>,
    /// How long it lasts.
    #[serde(default, deserialize_with = "de_opt_duration")]
    #[schemars(with = "DurationSchema")]
    duration: Option<Duration>,
}

/// A stretch fast-forwarded into `length`, marked by a fast-forward icon and the real time.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(transform = without_defaults)]
#[serde(deny_unknown_fields)]
#[schemars(extend("oneOf" = [{ "required": ["until"] }, { "required": ["duration"] }]))]
struct SpeedItem {
    /// How long it lasts in the video.
    #[serde(deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    length: Duration,
    /// Where the stretch starts.
    from: TimeRef,
    /// Where it ends.
    #[serde(default)]
    until: Option<TimeRef>,
    /// How long it really takes.
    #[serde(default, deserialize_with = "de_opt_duration")]
    #[schemars(with = "DurationSchema")]
    duration: Option<Duration>,
}

/// A zoom onto a point, a mark's position or the window under a mark, eased in at `from` and out at the end.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(transform = without_defaults)]
#[serde(deny_unknown_fields)]
#[schemars(extend("allOf" = [
    { "oneOf": [{ "required": ["at"] }, { "required": ["point"] }, { "required": ["window"] }] },
    { "oneOf": [{ "required": ["until"] }, { "required": ["duration"] }] },
]))]
struct ZoomItem {
    /// A mark recorded with a position, e.g. `mark: { name: results, at: { button: Run } }`.
    #[serde(default)]
    #[schemars(with = "MarkRef")]
    at: Option<MarkRef>,
    /// A screen position in pixels from the top-left corner.
    #[serde(default)]
    #[schemars(with = "DocPoint")]
    point: Option<DocPoint>,
    /// A mark recorded with a position, whose window the zoom frames with a margin, as far in as fits.
    #[serde(default)]
    #[schemars(with = "MarkRef")]
    window: Option<MarkRef>,
    /// How far to zoom in, from 1 to 3, 1.5 by default. For `window`, the window sets it.
    #[serde(default)]
    #[schemars(range(min = 1.0, max = 3.0))]
    scale: Option<f64>,
    /// When the zoom starts.
    from: TimeRef,
    /// When it ends.
    #[serde(default)]
    until: Option<TimeRef>,
    /// How long it lasts.
    #[serde(default, deserialize_with = "de_opt_duration")]
    #[schemars(with = "DurationSchema")]
    duration: Option<Duration>,
}

/// A moment: a mark, optionally moved by a duration, e.g. `installed`, `install + 3s` or `results - 0.5s`.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct TimeRef {
    mark: MarkName,
    /// Whether the offset moves the moment earlier.
    earlier: bool,
    offset: Duration,
}

impl TryFrom<String> for TimeRef {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let bad = || format!("expected a mark like `installed` or `install + 3s`, got `{text}`");
        // Split the mark from its offset
        let (name, offset) = match text.split_once(' ') {
            None => (text.as_str(), None),
            Some((name, offset)) => (name, Some(offset)),
        };
        let mark = MarkName::new(name).ok_or_else(bad)?;
        // Read the offset's direction and size
        let (earlier, offset) = match offset.map(|o| o.split_once(' ')) {
            None => (false, Duration::ZERO),
            Some(Some(("+", by))) => (false, tape::parse_duration(by).ok_or_else(bad)?),
            Some(Some(("-", by))) => (true, tape::parse_duration(by).ok_or_else(bad)?),
            Some(_) => return Err(bad()),
        };
        Ok(Self {
            mark,
            earlier,
            offset,
        })
    }
}

impl JsonSchema for TimeRef {
    fn schema_name() -> Cow<'static, str> {
        "Moment".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A mark of the tape, `start` or `end`, optionally moved by a duration.",
            "pattern": "^[a-z0-9-]+( [+-] ([0-9]+ms|[0-9]+(\\.[0-9]+)?[sm]))?$",
            "examples": ["start", "installed", "install + 3s", "results - 0.5s"],
        })
    }
}

/// A mark by name.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct MarkRef(MarkName);

impl TryFrom<String> for MarkRef {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        MarkName::new(&text)
            .map(Self)
            .ok_or("a mark name takes lowercase letters, digits and hyphens")
    }
}

impl JsonSchema for MarkRef {
    fn schema_name() -> Cow<'static, str> {
        "MarkRef".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^[a-z0-9-]+$", "examples": ["results"] })
    }
}

/// Parses a YAML edit file.
///
/// # Errors
///
/// The first problem found, at its line and column.
pub fn parse(source: &str) -> Result<Edit, ParseError> {
    serde_saphyr::from_str(source).map_err(|e| tape::yaml_error(&e))
}

/// The JSON Schema of an edit file, for editors to complete and check against.
#[must_use]
pub fn schema() -> String {
    let schema = schemars::schema_for!(Edit);
    // Serializing a schema to JSON always succeeds. The committed-schema test guards the result.
    serde_json::to_string_pretty(&schema).unwrap_or_default() + "\n"
}

/// An error at an item path such as `tracks.speed[1].from`.
fn error(path: String, message: impl Into<String>) -> ParseError {
    ParseError {
        at: Where::Step(path),
        message: message.into(),
    }
}

/// When an item starts and ends, as moments relative to marks.
struct Placement<'a> {
    path: String,
    from: &'a TimeRef,
    until: Option<&'a TimeRef>,
    duration: Option<Duration>,
}

impl Edit {
    /// Every item's placement, and each zoom's mark, as (path, mark name, whether it needs a position).
    fn references(&self) -> Vec<(String, &MarkName, bool)> {
        let mut refs = Vec::new();
        // Collect the marks each item's start and end name
        for placement in self.placements() {
            refs.push((
                format!("{}.from", placement.path),
                &placement.from.mark,
                false,
            ));
            // Add the end's mark when the item names one
            if let Some(until) = placement.until {
                refs.push((format!("{}.until", placement.path), &until.mark, false));
            }
        }
        // Collect each caption's mark
        for (index, caption) in self.tracks.caption.iter().enumerate() {
            refs.push((
                format!("tracks.caption[{index}].at"),
                &caption.at.mark,
                false,
            ));
        }
        // Collect each hold's mark
        for (index, hold) in self.tracks.hold.iter().enumerate() {
            refs.push((format!("tracks.hold[{index}].at"), &hold.at.mark, false));
        }
        // Collect each zoom's target mark, which needs a position
        for (index, zoom) in self.tracks.zoom.iter().enumerate() {
            // Take the mark the zoom centres on
            if let Some(MarkRef(mark)) = &zoom.at {
                refs.push((format!("tracks.zoom[{index}].at"), mark, true));
            }
            // Take the mark whose window the zoom frames
            if let Some(MarkRef(mark)) = &zoom.window {
                refs.push((format!("tracks.zoom[{index}].window"), mark, true));
            }
        }
        refs
    }

    /// Where every item lies, track by track.
    fn placements(&self) -> Vec<Placement<'_>> {
        let tracks = &self.tracks;
        let chapter = tracks
            .chapter
            .iter()
            .enumerate()
            .map(|(i, item)| Placement {
                path: format!("tracks.chapter[{i}]"),
                from: &item.from,
                until: item.until.as_ref(),
                duration: item.duration,
            });
        let speed = tracks.speed.iter().enumerate().map(|(i, item)| Placement {
            path: format!("tracks.speed[{i}]"),
            from: &item.from,
            until: item.until.as_ref(),
            duration: item.duration,
        });
        let zoom = tracks.zoom.iter().enumerate().map(|(i, item)| Placement {
            path: format!("tracks.zoom[{i}]"),
            from: &item.from,
            until: item.until.as_ref(),
            duration: item.duration,
        });
        chapter.chain(speed).chain(zoom).collect()
    }
}

/// Checks that every mark `edit` names is one `tape` sets, and that each zoom targets a mark with a position.
///
/// # Errors
///
/// The first item naming a mark the tape lacks, or ending both with `until` and `duration`, or with neither.
pub fn check(edit: &Edit, tape: &Tape) -> Result<(), ParseError> {
    let marks: Vec<(&str, bool)> = [(MarkName::START, false), (MarkName::END, false)]
        .into_iter()
        // Take each mark the tape sets, with whether it records a position
        .chain(tape.steps.iter().filter_map(|step| match step {
            Step::Mark { name, at } => Some((name.as_str(), at.is_some())),
            _ => None,
        }))
        .collect();
    validate(edit)?;
    // Match every mark the edit names against the tape's
    for (path, mark, needs_position) in edit.references() {
        // Accept a mark the tape sets, with a position for a zoom target, and report any other
        match marks.iter().find(|(name, _)| *name == mark.as_str()) {
            None => return Err(unknown(path, mark)),
            Some((_, false)) if needs_position => return Err(no_position(path, mark)),
            Some(_) => {}
        }
    }
    Ok(())
}

/// The rules an edit keeps whatever the recording: each item ends one way, speed-ups take time, zooms have
/// one centre and a scale in range.
fn validate(edit: &Edit) -> Result<(), ParseError> {
    // Hold each explanation long enough to read
    if let Some((field, message)) = edit.pace.as_ref().and_then(Pace::violation) {
        return Err(error(format!("pace.{field}"), message));
    }
    // Require every hold to take time
    for (index, hold) in edit.tracks.hold.iter().enumerate() {
        // Report a zero-length hold
        if hold.duration.is_zero() {
            return Err(error(
                format!("tracks.hold[{index}].duration"),
                "a hold must last longer than zero",
            ));
        }
    }
    // Require every item to end one way
    for placement in edit.placements() {
        // Accept an item that ends exactly one way and report the rest
        if placement.until.is_some() == placement.duration.is_some() {
            return Err(error(
                placement.path,
                "an item ends with exactly one of `until` or `duration`",
            ));
        }
    }
    // Require every speed-up to take time
    for (index, item) in edit.tracks.speed.iter().enumerate() {
        // Report a zero-length speed-up
        if item.length.is_zero() {
            return Err(error(
                format!("tracks.speed[{index}].length"),
                "a speed-up must last longer than zero",
            ));
        }
    }
    // Check each zoom's centre and scale
    for (index, item) in edit.tracks.zoom.iter().enumerate() {
        let centres = [
            item.at.is_some(),
            item.point.is_some(),
            item.window.is_some(),
        ];
        // Require exactly one centre for each zoom
        if centres.iter().filter(|given| **given).count() != 1 {
            return Err(error(
                format!("tracks.zoom[{index}]"),
                "a zoom takes exactly one of `at`, `point` or `window`",
            ));
        }
        // Report a scale given next to the window that sets it
        if item.window.is_some() && item.scale.is_some() {
            return Err(error(
                format!("tracks.zoom[{index}].scale"),
                "a `window` zoom takes its scale from the window",
            ));
        }
        // Report a scale out of range
        if scale(item).is_none() {
            return Err(error(
                format!("tracks.zoom[{index}].scale"),
                "`scale` must be between 1 and 3",
            ));
        }
    }
    Ok(())
}

/// How far a zoom item zooms in, if its scale lies in range.
fn scale(item: &ZoomItem) -> Option<ZoomScale> {
    item.scale
        .map_or(Some(ZoomScale::DEFAULT), ZoomScale::from_factor)
}

fn unknown(path: String, mark: &MarkName) -> ParseError {
    error(
        path,
        format!(
            "no mark `{}`; set it with a `mark` step in the tape",
            mark.as_str()
        ),
    )
}

fn no_position(path: String, mark: &MarkName) -> ParseError {
    error(
        path,
        format!(
            "mark `{}` has no position; give it one with `at`",
            mark.as_str()
        ),
    )
}

/// Where an item lies on the capture's clock: from its start until its end.
fn place(
    placement: &Placement<'_>,
    marks: &[MarkEntry],
) -> Result<(Duration, Duration), ParseError> {
    let from = moment(placement.from, marks, format!("{}.from", placement.path))?;
    // End at the named moment, or once the duration passes
    let until = match (placement.until, placement.duration) {
        (Some(until), _) => moment(until, marks, format!("{}.until", placement.path))?,
        (None, duration) => from.saturating_add(duration.unwrap_or_default()),
    };
    // Report an item that ends before it starts
    if until <= from {
        return Err(error(
            placement.path.clone(),
            "an item must end after it starts",
        ));
    }
    Ok((from, until))
}

/// The time `at` names in a recording with `marks`.
fn moment(at: &TimeRef, marks: &[MarkEntry], path: String) -> Result<Duration, ParseError> {
    let mark = find(marks, at.mark.as_str()).ok_or_else(|| unknown(path, &at.mark))?;
    // Move the mark's time by the offset in its direction
    Ok(if at.earlier {
        mark.at.saturating_sub(at.offset)
    } else {
        mark.at.saturating_add(at.offset)
    })
}

fn find<'a>(marks: &'a [MarkEntry], name: &str) -> Option<&'a MarkEntry> {
    marks.iter().find(|mark| mark.name == name)
}

/// A view of the screen: its centre in pixels and how far it zooms in, in percent.
type View = (u32, u32, u16);

/// The full screen.
const FULL: View = (SCREEN.0 / 2, SCREEN.1 / 2, 100);

/// The timeline of `file` with `edit` on top of the tape's own after effects.
///
/// # Errors
///
/// An item naming a mark the recording lacks, ending before it starts, or speeding up a stretch another
/// speed-up covers, at the item's path.
pub fn apply(edit: &Edit, file: TimelineFile) -> Result<TimelineFile, ParseError> {
    validate(edit)?;
    let marks = &file.marks;
    let placements = edit.placements();
    let (chapter_items, rest) = placements.split_at(edit.tracks.chapter.len());
    let (speeds, zooms) = rest.split_at(edit.tracks.speed.len());

    // Lay the edit's chapters over the tape's, with an empty one hiding what lies beneath
    let chapters = layered_texts(&file.chapters, &edit.tracks.chapter, chapter_items, marks)?;

    // Lay speed-ups side by side
    let mut warps: Vec<(WarpEntry, Option<&str>)> =
        file.warps.iter().map(|warp| (warp.clone(), None)).collect();
    // Place each of the edit's speed-ups among the tape's warps
    for (item, placement) in edit.tracks.speed.iter().zip(speeds) {
        let (start, end) = place(placement, marks)?;
        let warp = WarpEntry {
            start,
            end,
            length: item.length,
        };
        warps.push((warp, Some(placement.path.as_str())));
    }
    warps.sort_by_key(|(warp, _)| warp.start);
    let overlap = warps
        .iter()
        .zip(warps.iter().skip(1))
        .find(|(before, after)| after.0.start < before.0.end);
    // Report speed-ups that overlap
    if let Some((before, after)) = overlap {
        // Point at the edit's speed-up, since the tape's own warps lie apart
        let path = after.1.or(before.1).unwrap_or("tracks.speed");
        return Err(error(
            path.to_owned(),
            "speed-ups must not overlap; end one before the next starts",
        ));
    }
    let warps: Vec<WarpEntry> = warps.into_iter().map(|(warp, _)| warp).collect();

    // Stop the video for each hold between speed-ups
    let mut holds = file.holds.clone();
    // Place each of the edit's holds outside every speed-up
    for (index, item) in edit.tracks.hold.iter().enumerate() {
        let path = format!("tracks.hold[{index}].at");
        let at = moment(&item.at, marks, path.clone())?;
        // Report a hold within a speed-up
        if warps.iter().any(|warp| warp.start < at && at < warp.end) {
            return Err(error(path, "a hold must not fall within a speed-up"));
        }
        holds.push(HoldEntry {
            at,
            length: item.duration,
        });
    }
    holds.sort_by_key(|hold| hold.at);
    let captions = placed_captions(&edit.tracks.caption, &file.captions, &warps, marks)?;

    // Turn the tape's changes of view into stretches, under the edit's zooms
    let end = find(marks, MarkName::END).map_or(Duration::MAX, |mark| mark.at);
    let mut layers: Vec<(Duration, Duration, View)> = file
        .zooms
        .iter()
        .zip(file.zooms.iter().skip(1).map(|next| next.at).chain([end]))
        .filter(|(zoom, until)| zoom.percent > 100 && zoom.at < *until)
        .map(|(zoom, until)| (zoom.at, until, (zoom.x, zoom.y, zoom.percent)))
        .collect();
    // Lay each of the edit's zooms over the tape's
    for (item, placement) in edit.tracks.zoom.iter().zip(zooms) {
        // Find each zoom's centre and scale from its target
        let (centre, percent) = match (&item.at, &item.point, &item.window) {
            // Centre on the mark's position
            (Some(MarkRef(name)), _, _) => {
                let path = format!("{}.at", placement.path);
                let mark = find(marks, name.as_str()).ok_or_else(|| unknown(path.clone(), name))?;
                let centre = mark.x.zip(mark.y).ok_or_else(|| no_position(path, name))?;
                (centre, scale(item).unwrap_or(ZoomScale::DEFAULT).percent())
            }
            // Centre on the given point
            (None, Some(point), _) => (
                (point.x, point.y),
                scale(item).unwrap_or(ZoomScale::DEFAULT).percent(),
            ),
            // Frame the mark's window
            (None, None, Some(MarkRef(name))) => {
                let path = format!("{}.window", placement.path);
                let mark = find(marks, name.as_str()).ok_or_else(|| unknown(path.clone(), name))?;
                let window = mark.window.ok_or_else(|| {
                    error(
                        path,
                        format!("mark `{}` found no window under it", name.as_str()),
                    )
                })?;
                fit(window)
            }
            // Fall back to the full screen, as `validate` gives every zoom a centre first
            (None, None, None) => ((FULL.0, FULL.1), 100),
        };
        let (from, until) = place(placement, marks)?;
        // Show the full screen for a zoom at 100 percent
        let view = if percent == 100 {
            FULL
        } else {
            // Centre the view on the target
            (centre.0, centre.1, percent)
        };
        layers.push((from, until, view));
    }
    let zooms = changes(&layer(&layers), end)
        .into_iter()
        .map(|(at, (x, y, percent))| ZoomEntry { at, x, y, percent })
        .collect();

    Ok(TimelineFile {
        pace: edit.pace.unwrap_or(file.pace),
        warps,
        chapters,
        captions,
        holds,
        zooms,
        ..file
    })
}

/// The tape's `captions` with the edit's `items` among them, in order. Each holds the video, so none falls
/// within a speed-up.
fn placed_captions(
    items: &[CaptionItem],
    captions: &[CaptionEntry],
    warps: &[WarpEntry],
    marks: &[MarkEntry],
) -> Result<Vec<CaptionEntry>, ParseError> {
    let mut placed = captions.to_vec();
    // Place each caption at its moment
    for (index, item) in items.iter().enumerate() {
        let path = format!("tracks.caption[{index}].at");
        let at = moment(&item.at, marks, path.clone())?;
        // Report a caption within a speed-up
        if warps.iter().any(|warp| warp.start < at && at < warp.end) {
            return Err(error(path, "a caption must not fall within a speed-up"));
        }
        placed.push(CaptionEntry {
            text: item.text.0.clone(),
            at,
        });
    }
    placed.sort_by_key(|caption| caption.at);
    Ok(placed)
}

/// The `items` of a chapter track laid over `beneath`. An empty text hides what lies beneath.
fn layered_texts(
    beneath: &[TextEntry],
    items: &[TextItem],
    placements: &[Placement<'_>],
    marks: &[MarkEntry],
) -> Result<Vec<TextEntry>, ParseError> {
    let mut layers: Vec<(Duration, Duration, String)> = beneath
        .iter()
        .map(|text| (text.start, text.end, text.text.clone()))
        .collect();
    // Lay each of the edit's items over what lies beneath
    for (item, placement) in items.iter().zip(placements) {
        let (from, until) = place(placement, marks)?;
        layers.push((from, until, item.text.0.clone()));
    }
    Ok(layer(&layers)
        .into_iter()
        .filter(|(_, _, text)| !text.is_empty())
        .map(|(start, end, text)| TextEntry { text, start, end })
        .collect())
}

/// Space kept around a window a zoom frames, in pixels.
const WINDOW_MARGIN: u32 = 40;

/// The view framing `window` with [`WINDOW_MARGIN`] around it: its centre, and the zoom in percent as far as
/// it fits, from 100 to 300.
fn fit(window: WindowEntry) -> ((u32, u32), u16) {
    let room = |screen: u32, size: u32| {
        u64::from(screen) * 100 / u64::from(size + 2 * WINDOW_MARGIN).max(1)
    };
    let percent = room(SCREEN.0, window.w)
        .min(room(SCREEN.1, window.h))
        .clamp(100, 300);
    let centre = (
        window.x.saturating_add(window.w / 2),
        window.y.saturating_add(window.h / 2),
    );
    (centre, u16::try_from(percent).unwrap_or(300))
}

/// What shows where items lie on top of each other, later over earlier: runs of (start, end, value) in order,
/// with touching runs of one value joined.
fn layer<T: Clone + PartialEq>(items: &[(Duration, Duration, T)]) -> Vec<(Duration, Duration, T)> {
    let mut cuts: Vec<Duration> = items.iter().flat_map(|(s, e, _)| [*s, *e]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut runs: Vec<(Duration, Duration, T)> = Vec::new();
    // Find what shows between each pair of neighbouring cuts
    for (&from, &to) in cuts.iter().zip(cuts.iter().skip(1)) {
        // Pass over empty stretches between items
        let Some((_, _, top)) = items
            .iter()
            .rev()
            .find(|(start, end, _)| *start <= from && to <= *end)
        else {
            continue;
        };
        // Join a stretch onto the run it continues, or start a new run
        match runs.last_mut() {
            Some((_, end, value)) if *end == from && value == top => *end = to,
            _ => runs.push((from, to, top.clone())),
        }
    }
    runs
}

/// The changes of view zoom `runs` make, back to the full screen between and after them, each before `end`.
fn changes(runs: &[(Duration, Duration, View)], end: Duration) -> Vec<(Duration, View)> {
    // Gather each run's view and the return to the full screen where it ends
    let mut wanted: Vec<(Duration, View)> = Vec::new();
    // Add each run, and let one starting right on a return replace it
    for (start, stop, view) in runs {
        // Drop the return the run starts on
        if wanted.last().is_some_and(|(at, _)| at == start) {
            wanted.pop();
        }
        wanted.extend([(*start, *view), (*stop, FULL)]);
    }
    let mut now = FULL;
    wanted.retain(|(at, view)| {
        let keep = *view != now && *at < end;
        // Track the view each kept change leads to
        if keep {
            now = *view;
        }
        keep
    });
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{CAPTURE, OUTPUT};

    /// A span of whole seconds.
    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// A mark of the name at whole seconds, on the point when one is given.
    fn mark(name: &str, at: u64, position: Option<(u32, u32)>) -> MarkEntry {
        MarkEntry {
            name: name.into(),
            at: secs(at),
            x: position.map(|p| p.0),
            y: position.map(|p| p.1),
            window: None,
        }
    }

    /// A timeline from 0 s to 100 s, marking `built` at 40 s and `results` at 60 s on (400, 300).
    fn timeline() -> TimelineFile {
        TimelineFile {
            version: crate::version::Version::CURRENT,
            video: CAPTURE.into(),
            warps: Vec::new(),
            chapters: Vec::new(),
            captions: Vec::new(),
            holds: Vec::new(),
            zooms: Vec::new(),
            marks: vec![
                mark("start", 0, None),
                mark("built", 40, None),
                mark("results", 60, Some((400, 300))),
                mark("end", 100, None),
            ],
            keys: Vec::new(),
            sleeps: Vec::new(),
            pace: Pace::default(),
        }
    }

    /// The timeline after the edit the YAML describes.
    fn applied(yaml: &str, file: TimelineFile) -> Result<TimelineFile, ParseError> {
        apply(&parse(yaml).unwrap(), file)
    }

    /// A text shown between two moments in whole seconds.
    fn shown(text: &str, start: u64, end: u64) -> TextEntry {
        TextEntry {
            text: text.into(),
            start: secs(start),
            end: secs(end),
        }
    }

    // A moment takes an offset either way from its mark.
    #[test]
    fn moments_take_an_offset_either_way() {
        let yaml = "version: 1\ntracks:\n  chapter:\n    - { text: a, from: built + 2s, until: results - 500ms }\n";

        let file = applied(yaml, timeline()).unwrap();

        assert_eq!(file.chapters[0].start, secs(42));
        assert_eq!(file.chapters[0].end, Duration::from_millis(59_500));
    }

    // A moment is a mark, optionally with an offset written with spaces around the sign and a unit.
    #[test]
    fn moments_take_a_spaced_offset_in_a_unit() {
        // Refuse every moment beyond a mark with a spaced offset in a unit
        for bad in [
            "built +2s",
            "built + 2",
            "Built",
            "built * 2s",
            "built + 2s extra",
        ] {
            let yaml = format!(
                "version: 1\ntracks:\n  chapter:\n    - {{ text: a, from: {bad}, duration: 1s }}\n"
            );

            let parsed = parse(&yaml);

            assert!(parsed.is_err(), "{bad}");
        }
    }

    // A later text lies on top of earlier ones, and an empty one hides those beneath.
    #[test]
    fn a_later_text_lies_on_top_and_an_empty_one_hides_those_beneath() {
        let mut file = timeline();
        file.chapters = vec![shown("tape", 0, 100)];

        let file = applied(
            "version: 1\ntracks:\n  chapter:\n    - { text: edit, from: built, until: results }\n    - { text: '', from: start + 90s, until: end }\n",
            file,
        )
        .unwrap();

        assert_eq!(
            file.chapters,
            [
                shown("tape", 0, 40),
                shown("edit", 40, 60),
                shown("tape", 60, 90)
            ]
        );
    }

    // Speed-ups join the tape's warps in order.
    #[test]
    fn speed_ups_join_the_tapes_warps_in_order() {
        let mut file = timeline();
        file.warps = vec![WarpEntry {
            start: secs(70),
            end: secs(80),
            length: secs(1),
        }];

        let file = applied(
            "version: 1\ntracks:\n  speed:\n    - { length: 5s, from: start + 10s, until: built }\n",
            file,
        )
        .unwrap();

        let warps: Vec<_> = file.warps.iter().map(|w| (w.start, w.length)).collect();
        assert_eq!(warps, [(secs(10), secs(5)), (secs(70), secs(1))]);
    }

    // Speed-ups lie side by side, and two that overlap meet an error.
    #[test]
    fn speed_ups_lie_side_by_side() {
        let yaml = "version: 1\ntracks:\n  speed:\n    - { length: 1s, from: start, until: results }\n    - { length: 1s, from: built, duration: 5s }\n";

        let err = applied(yaml, timeline()).unwrap_err();

        assert_eq!(err.at, Where::Step("tracks.speed[1]".into()), "{err}");
    }

    /// A zoom at whole seconds onto the point, at the scale in percent.
    fn view(at: u64, x: u32, y: u32, percent: u16) -> ZoomEntry {
        ZoomEntry {
            at: secs(at),
            x,
            y,
            percent,
        }
    }

    /// A window at the point with the size.
    fn window(x: u32, y: u32, w: u32, h: u32) -> WindowEntry {
        WindowEntry { x, y, w, h }
    }

    // A window is framed as far in as it fits on the screen with its margin, up to 3×.
    #[test]
    fn a_window_is_framed_as_far_in_as_it_fits() {
        // Frame a window that fits 3× both ways, as 1920 / (560 + 80) = 3 and 1080 / (280 + 80) = 3
        let fitting = fit(window(680, 400, 560, 280));
        // Stop a small dialog at 3×
        let dialog = fit(window(800, 500, 200, 100));
        // Take the tighter axis for a wide window, as 1920 / (1200 + 80) = 1.5 and 1080 / (600 + 80) = 1.58
        let wide = fit(window(100, 200, 1200, 600));
        // Keep the full screen for a window nearly as large as the screen
        let large = fit(window(0, 0, 1920, 1050));

        assert_eq!(fitting, ((960, 540), 300));
        assert_eq!(dialog.1, 300);
        assert_eq!(wide, ((700, 500), 150));
        assert_eq!(large.1, 100);
    }

    // A window zoom frames the window its mark found.
    #[test]
    fn a_window_zoom_frames_the_window_under_its_mark() {
        let mut file = timeline();
        file.marks[2].window = Some(window(100, 200, 1200, 600));

        let file = applied(
            "version: 1\ntracks:\n  zoom:\n    - { window: results, from: results, duration: 10s }\n",
            file,
        )
        .unwrap();

        assert_eq!(
            file.zooms,
            [view(60, 700, 500, 150), view(70, 960, 540, 100)]
        );
    }

    // A window zoom asks for a mark that found a window under it.
    #[test]
    fn a_window_zoom_asks_for_a_window_under_its_mark() {
        let yaml =
            "version: 1\ntracks:\n  zoom:\n    - { window: results, from: results, duration: 10s }\n";

        let err = applied(yaml, timeline()).unwrap_err();

        assert_eq!(err.at, Where::Step("tracks.zoom[0].window".into()));
        assert!(err.message.contains("found no window"), "{err}");
    }

    // A window zoom takes its centre and its scale from the window alone.
    #[test]
    fn a_window_zoom_takes_centre_and_scale_from_the_window() {
        // Refuse a window zoom that also names a point or a scale
        for bad in [
            "version: 1\ntracks:\n  zoom:\n    - { window: results, at: results, from: start, until: end }\n",
            "version: 1\ntracks:\n  zoom:\n    - { window: results, scale: 2, from: start, until: end }\n",
        ] {
            let outcome = applied(bad, timeline());

            assert!(outcome.is_err(), "{bad}");
        }
    }

    // A zoom onto a mark moves in at its start and back out at its end.
    #[test]
    fn a_zoom_onto_a_mark_eases_in_and_back_out() {
        let yaml = "version: 1\ntracks:\n  zoom:\n    - { at: results, scale: 2, from: results - 1s, duration: 10s }\n";

        let file = applied(yaml, timeline()).unwrap();

        assert_eq!(
            file.zooms,
            [view(59, 400, 300, 200), view(69, 960, 540, 100)]
        );
    }

    // An edit zoom lies over the tape's zoom and hands back to it at its end.
    #[test]
    fn an_edit_zoom_lies_over_the_tapes_and_hands_back_to_it() {
        let mut file = timeline();
        // Zoom the tape in at 10 s and out at 50 s
        file.zooms = vec![view(10, 100, 100, 150), view(50, 960, 540, 100)];

        let file = applied(
            "version: 1\ntracks:\n  zoom:\n    - { point: { x: 800, y: 600 }, from: start + 20s, until: start + 30s }\n    - { point: { x: 1, y: 1 }, scale: 1, from: start + 40s, until: end }\n",
            file,
        )
        .unwrap();

        assert_eq!(
            file.zooms,
            [
                view(10, 100, 100, 150),
                view(20, 800, 600, 150),
                view(30, 100, 100, 150),
                view(40, 960, 540, 100),
            ]
        );
    }

    // A tape zoom left on lasts to the end.
    #[test]
    fn a_tape_zoom_left_on_lasts_to_the_end() {
        let mut file = timeline();
        file.zooms = vec![view(10, 100, 100, 150)];

        let file = applied("version: 1\ntracks: {}\n", file).unwrap();

        assert_eq!(file.zooms, [view(10, 100, 100, 150)]);
    }

    // Errors name the item and the field they concern.
    #[test]
    fn errors_name_the_item() {
        let at = |yaml: &str| applied(yaml, timeline()).unwrap_err().at;

        let unknown_mark =
            at("version: 1\ntracks:\n  chapter:\n    - { text: a, from: start, until: missing }\n");
        let backwards =
            at("version: 1\ntracks:\n  chapter:\n    - { text: a, from: results, until: built }\n");
        let both_ends = at("version: 1\ntracks:\n  chapter:\n    - { text: a, from: start, until: end, duration: 1s }\n");
        let unplaced_mark =
            at("version: 1\ntracks:\n  zoom:\n    - { at: built, from: start, until: end }\n");
        let far_scale = at("version: 1\ntracks:\n  zoom:\n    - { point: { x: 1, y: 1 }, scale: 4, from: start, until: end }\n");

        assert_eq!(unknown_mark, Where::Step("tracks.chapter[0].until".into()));
        assert_eq!(backwards, Where::Step("tracks.chapter[0]".into()));
        assert_eq!(both_ends, Where::Step("tracks.chapter[0]".into()));
        assert_eq!(unplaced_mark, Where::Step("tracks.zoom[0].at".into()));
        assert_eq!(far_scale, Where::Step("tracks.zoom[0].scale".into()));
    }

    // An unknown track points at its line.
    #[test]
    fn unknown_tracks_point_at_their_line() {
        let err = parse("version: 1\ntracks:\n  sound: []\n").unwrap_err();

        assert!(matches!(err.at, Where::Position { line: 3, .. }));
    }

    /// A timeline whose tape sets a three-second title.
    fn paced_timeline() -> TimelineFile {
        TimelineFile {
            pace: Pace {
                title: secs(3),
                ..Pace::default()
            },
            ..timeline()
        }
    }

    // An edit file that leaves the pace open keeps the tape's.
    #[test]
    fn an_edit_keeps_the_tapes_pace_by_default() {
        let file = paced_timeline();
        let tape_pace = file.pace;

        let named = parse("version: 1\ntracks: {}\n").unwrap().pace();
        let kept = applied("version: 1\n", file).unwrap().pace;

        assert_eq!(named, None);
        assert_eq!(kept, tape_pace);
    }

    // An edit file naming a pace replaces the tape's.
    #[test]
    fn an_edit_naming_a_pace_replaces_the_tapes() {
        let file = paced_timeline();

        let pace = applied("version: 1\npace: { still: off }\n", file)
            .unwrap()
            .pace;

        assert_eq!(
            pace,
            Pace {
                still: crate::pace::Still::Off,
                ..Pace::default()
            }
        );
    }

    // An edit file's pace holds each explanation long enough to read.
    #[test]
    fn an_edit_pace_holds_long_enough_to_read() {
        let short = applied("version: 1\npace: { title: 100ms }\n", timeline()).unwrap_err();

        assert_eq!(short.at, Where::Step("pace.title".into()), "{short}");
    }

    // Overlays sit in fixed places, so an edit file meets an error at a `bar` field.
    #[test]
    fn an_edit_file_places_overlays_in_fixed_places() {
        let err = parse("version: 1\nbar: { at: top }\n").unwrap_err();

        assert!(matches!(err.at, Where::Position { line: 2, .. }), "{err}");
        assert!(err.message.contains("bar"), "{err}");
    }

    // Captions fall on marks in order among the tape's.
    #[test]
    fn captions_fall_on_marks_in_order_among_the_tapes() {
        let mut file = timeline();
        file.captions = vec![CaptionEntry {
            text: "tape".into(),
            at: secs(50),
        }];

        let file = applied(
            "version: 1\ntracks:\n  caption:\n    - { text: later, at: results }\n    - { text: first, at: built }\n",
            file,
        )
        .unwrap();

        let captions: Vec<(&str, Duration)> = file
            .captions
            .iter()
            .map(|c| (c.text.as_str(), c.at))
            .collect();
        assert_eq!(
            captions,
            [("first", secs(40)), ("tape", secs(50)), ("later", secs(60))]
        );
    }

    // Captions fall outside speed-ups.
    #[test]
    fn captions_fall_outside_speed_ups() {
        let yaml = "version: 1\ntracks:\n  speed:\n    - { length: 1s, from: built, until: results }\n  caption:\n    - { text: x, at: built + 5s }\n";

        let err = applied(yaml, timeline()).unwrap_err();

        assert_eq!(err.at, Where::Step("tracks.caption[0].at".into()));
    }

    // Captions explain each step, so a `comment` track meets an error.
    #[test]
    fn captions_explain_steps_in_place_of_a_comment_track() {
        let err = parse("version: 1\ntracks:\n  comment: []\n").unwrap_err();

        assert!(matches!(err.at, Where::Position { line: 3, .. }), "{err}");
    }

    // Holds fall on marks in order.
    #[test]
    fn holds_fall_on_marks_in_order() {
        let yaml = "version: 1\ntracks:\n  hold:\n    - { at: results + 1s, duration: 3s }\n    - { at: built, duration: 2s }\n";

        let file = applied(yaml, timeline()).unwrap();

        let holds: Vec<(Duration, Duration)> =
            file.holds.iter().map(|h| (h.at, h.length)).collect();
        assert_eq!(holds, [(secs(40), secs(2)), (secs(61), secs(3))]);
    }

    // Holds fall outside speed-ups.
    #[test]
    fn holds_fall_outside_speed_ups() {
        let yaml = "version: 1\ntracks:\n  speed:\n    - { length: 1s, from: built, until: results }\n  hold:\n    - { at: built + 5s, duration: 1s }\n";

        let err = applied(yaml, timeline()).unwrap_err();

        assert_eq!(err.at, Where::Step("tracks.hold[0].at".into()));
    }

    // Holds last longer than zero.
    #[test]
    fn holds_last_longer_than_zero() {
        let yaml = "version: 1\ntracks:\n  hold:\n    - { at: built, duration: 0s }\n";

        let zero = applied(yaml, timeline()).unwrap_err();

        assert_eq!(zero.at, Where::Step("tracks.hold[0].duration".into()));
    }

    // The check holds an edit to the marks its tape sets.
    #[test]
    fn check_holds_an_edit_to_the_tapes_marks() {
        let tape = tape::parse(
            &format!("version: 1\noutput: {OUTPUT}\nsteps:\n  - mark: built\n  - mark: {{ name: results, at: {{ point: {{ x: 1, y: 1 }} }} }}\n"),
        )
        .unwrap();
        let ok =
            parse("version: 1\ntracks:\n  zoom:\n    - { at: results, from: built, until: end }\n")
                .unwrap();
        let bad =
            parse("version: 1\ntracks:\n  zoom:\n    - { at: built, from: start, until: nope }\n")
                .unwrap();

        let accepted = check(&ok, &tape);
        let refused = check(&bad, &tape);

        assert_eq!(accepted, Ok(()));
        assert_eq!(
            refused.unwrap_err().at,
            Where::Step("tracks.zoom[0].until".into())
        );
    }

    // Layers join touching runs of one value into one.
    #[test]
    fn layers_join_touching_runs_of_one_value() {
        let runs = layer(&[
            (secs(0), secs(10), 'a'),
            (secs(5), secs(8), 'a'),
            (secs(20), secs(30), 'b'),
        ]);

        assert_eq!(runs, [(secs(0), secs(10), 'a'), (secs(20), secs(30), 'b')]);
    }

    // The committed edit schema matches the one the code generates.
    #[test]
    fn committed_schema_is_current() {
        let generated = schema();

        assert_eq!(
            include_str!("../schema/taperec-edit.schema.json"),
            generated,
            "regenerate with cargo run -q -- schema edit > schema/taperec-edit.schema.json"
        );
    }
}
