//! What the overlays show, frame by frame, in the video's time. Text explains, symbols stay:
//!
//! - **Moments** explain in focus while the video holds: a new chapter's title, each step's caption with the
//!   keys pressed right after it, and each shortcut on its own. A moment appears in the centre, holds, then
//!   leaves: the title glides to the bottom left and rests there for its chapter, the others fade where they
//!   stand.
//! - **Effects** report what the video does, at the bottom right, while the video runs: a fast-forward icon
//!   with the real time a stretch took, or a zoom icon with its factor. One shows at a time; the next one
//!   replaces it.

use std::time::Duration;

use crate::overlay::{self, Icon, Look, Part, Row};
use crate::warp::{self, Hold, TimelineFile, Timing, WarpEntry, SCREEN};

/// How long an element takes to appear.
pub const APPEAR: Duration = Duration::from_millis(350);
/// How long a moment takes to leave the centre.
pub const SETTLE: Duration = Duration::from_millis(600);
/// How long a resting element takes to fade out.
const FADE: Duration = Duration::from_millis(300);
/// How long an effect shows at the least, so none merely flashes.
const EFFECT_SHOWN: Duration = Duration::from_secs(1);
/// How close after a caption a shortcut joins it, rather than holding the video on its own.
const KEY_JOIN: Duration = Duration::from_secs(1);
/// The text size of a moment in the centre, in pixels per em.
const ANNOUNCE_SIZE: f32 = 64.0;
/// The text size of an element at rest.
const REST_SIZE: f32 = 30.0;
/// A moment's size as it starts to appear, against its full size.
const GROW_FROM: f32 = 0.8;
/// The space between the screen's edges and an element at rest, in pixels.
const MARGIN: f32 = 48.0;
/// How far an effect rises as it appears, in pixels.
const RISE: f32 = 16.0;
/// A row's height and the gap between a moment's rows, in text sizes, as the overlays draw them.
const ROW_HEIGHT: f32 = 1.9;
const ROW_GAP: f32 = 0.56;

/// An explanation that holds the video: its rows, how long it holds and what becomes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// When it holds the video, on the capture's clock from its first frame.
    pub at: Duration,
    /// How long it holds.
    pub length: Duration,
    /// Its rows, top to bottom: a label, then keycaps.
    pub rows: Vec<Vec<Part>>,
    /// Whether it is a chapter's title, which rests at the bottom left once announced.
    pub title: bool,
}

/// The moments of `timeline`, whose capture starts at `start`, in order: each chapter's first showing, each
/// caption with the shortcut pressed right after it, and each other shortcut outside the warps.
#[must_use]
pub fn moments(timeline: &TimelineFile, start: Duration) -> Vec<Moment> {
    let pace = timeline.pace;
    let since = |t: Duration| t.saturating_sub(start);
    let mut moments: Vec<Moment> = first_chapters(timeline)
        .map(|chapter| Moment {
            at: since(chapter.start),
            length: pace.title,
            rows: vec![vec![Part::Label(chapter.text.clone())]],
            title: true,
        })
        .collect();
    let mut keys: Vec<_> = timeline
        .keys
        .iter()
        .filter(|key| {
            !timeline
                .warps
                .iter()
                .any(|w| w.start <= key.at && key.at < w.end)
        })
        .collect();
    // Announce each caption, with the first shortcut pressed right after it
    for (index, caption) in timeline.captions.iter().enumerate() {
        let next = timeline
            .captions
            .get(index + 1)
            .map_or(Duration::MAX, |next| next.at);
        let joins = keys
            .iter()
            .position(|key| key.at >= caption.at && key.at < (caption.at + KEY_JOIN).min(next));
        let mut rows = vec![vec![Part::Label(caption.text.clone())]];
        // Show the joining shortcut's keycaps under the caption
        if let Some(position) = joins {
            rows.push(keycaps(&keys.remove(position).labels));
        }
        moments.push(Moment {
            at: since(caption.at),
            length: pace.caption,
            rows,
            title: false,
        });
    }
    // Explain each other shortcut on its own
    moments.extend(keys.into_iter().map(|key| Moment {
        at: since(key.at),
        length: pace.caption,
        rows: vec![keycaps(&key.labels)],
        title: false,
    }));
    moments.sort_by_key(|moment| moment.at);
    moments
}

/// The holds `moments` add to the video.
#[must_use]
pub fn holds(moments: &[Moment]) -> Vec<Hold> {
    moments
        .iter()
        .map(|moment| Hold {
            at: moment.at,
            length: moment.length,
        })
        .collect()
}

/// One keycap part per label.
fn keycaps(labels: &[String]) -> Vec<Part> {
    labels.iter().cloned().map(Part::Key).collect()
}

/// The chapters of `timeline` whose title shows for the first time.
fn first_chapters(timeline: &TimelineFile) -> impl Iterator<Item = &warp::TextEntry> {
    let mut seen: Vec<&str> = Vec::new();
    timeline.chapters.iter().filter(move |chapter| {
        let new = !seen.contains(&chapter.text.as_str());
        // Remember a title on its first showing
        if new {
            seen.push(&chapter.text);
        }
        new
    })
}

/// A moment placed in the video's time.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    /// When it starts to appear.
    start: Duration,
    /// How long it holds the video in all.
    length: Duration,
    /// Its rows, top to bottom.
    rows: Vec<Vec<Part>>,
    /// Where a title comes to rest, as its row's centre.
    rest: Option<(f32, f32)>,
}

/// An element at rest in a fixed place: a chapter's title or an effect.
#[derive(Debug, Clone, PartialEq)]
struct Resting {
    parts: Vec<Part>,
    /// When it shows, and when it starts to fade out.
    from: Duration,
    until: Duration,
    /// Its row's centre.
    centre: (f32, f32),
    /// Whether it appears in place with a short rise, rather than arriving from a moment.
    rises: bool,
}

/// Everything the overlays show over the video, ready to give each frame its look.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    moments: Vec<Placed>,
    titles: Vec<Resting>,
    effects: Vec<Resting>,
    /// How long the video runs.
    pub end: Duration,
}

/// The scene of `timeline`, whose capture starts at `start`: its `moments`, the titles they leave at rest,
/// and the effects of `warps`, the visible speed-ups, and of the zooms, all timed by `timing`.
///
/// # Errors
///
/// An unreadable bundled font, or text that fails to shape, measuring a row.
pub fn scene(
    timeline: &TimelineFile,
    warps: &[WarpEntry],
    moments: &[Moment],
    timing: &Timing,
    start: Duration,
) -> Result<Scene, overlay::Error> {
    let out = |t: Duration| timing.output(t.saturating_sub(start));
    let end = out(warp::end_of(timeline));
    let mut placed = Vec::new();
    let mut stacked: Option<(Duration, Duration)> = None;
    // Place each moment after the holds before it, one after another at the same instant
    for moment in moments {
        let before = stacked
            .filter(|(at, _)| *at == moment.at)
            .map_or(Duration::ZERO, |(_, length)| length);
        let begins = timing.output(moment.at) + before;
        stacked = Some((moment.at, before + moment.length));
        // Give a title its resting place at the bottom left
        let rest = match moment.rows.first() {
            Some(parts) if moment.title => Some(rest_left(parts)?),
            _ => None,
        };
        placed.push(Placed {
            start: begins,
            length: moment.length,
            rows: moment.rows.clone(),
            rest,
        });
    }
    let titles = titles(timeline, &placed, &out)?;
    let effects = effects(timeline, warps, &out, end)?;
    Ok(Scene {
        moments: placed,
        titles,
        effects,
        end,
    })
}

/// Each chapter's title at rest: arriving from its moment, or appearing in place when the chapter returns.
fn titles(
    timeline: &TimelineFile,
    placed: &[Placed],
    out: &impl Fn(Duration) -> Duration,
) -> Result<Vec<Resting>, overlay::Error> {
    let mut titles = Vec::new();
    // Rest each chapter's title for as long as the chapter lasts
    for chapter in &timeline.chapters {
        let parts = vec![Part::Label(chapter.text.clone())];
        let arriving = placed.iter().find(|moment| {
            moment.rest.is_some()
                && moment.start == out(chapter.start)
                && moment.rows.first() == Some(&parts)
        });
        let (from, rises) = arriving.map_or((out(chapter.start), true), |moment| {
            (moment.start + moment.length, false)
        });
        titles.push(Resting {
            centre: rest_left(&parts)?,
            parts,
            from,
            until: out(chapter.end),
            rises,
        });
    }
    Ok(titles)
}

/// The effects at the bottom right: each visible speed-up with its real time, then each zoom with its factor.
/// Each shows a second at the least, and the next one replaces it.
fn effects(
    timeline: &TimelineFile,
    warps: &[WarpEntry],
    out: &impl Fn(Duration) -> Duration,
    end: Duration,
) -> Result<Vec<Resting>, overlay::Error> {
    let mut spans: Vec<(Duration, Duration, Vec<Part>)> = warps
        .iter()
        .filter(|warp| warp.end.saturating_sub(warp.start) > warp.length)
        .map(|warp| {
            let real = warp.end.saturating_sub(warp.start);
            let parts = vec![Part::Icon(Icon::FastForward), Part::Unit(warp::took(real))];
            (out(warp.start), out(warp.end), parts)
        })
        .collect();
    let zooms = &timeline.zooms;
    let ends = zooms.iter().skip(1).map(|next| out(next.at)).chain([end]);
    // Mark each stretch zoomed in with its factor
    for (zoom, until) in zooms.iter().zip(ends) {
        // Mark only the views zoomed in
        if zoom.percent > 100 {
            let factor = format!("{}×", warp::factor(zoom.percent));
            spans.push((
                out(zoom.at),
                until,
                vec![Part::Icon(Icon::ZoomIn), Part::Unit(factor)],
            ));
        }
    }
    spans.sort_by_key(|(from, _, _)| *from);
    let mut effects: Vec<Resting> = Vec::new();
    // Give each effect its second, and let it replace the one before
    for (from, until, parts) in spans {
        let from = effects
            .last()
            .map_or(from, |before| from.max(before.from + EFFECT_SHOWN));
        // End the effect before at this one
        if let Some(before) = effects.last_mut() {
            before.until = before.until.min(from);
        }
        effects.push(Resting {
            centre: rest_right(&parts)?,
            parts,
            from,
            until: until
                .max(from + EFFECT_SHOWN)
                .min(end.max(from + EFFECT_SHOWN)),
            rises: true,
        });
    }
    Ok(effects)
}

/// Where a row of `parts` rests at the bottom left.
fn rest_left(parts: &[Part]) -> Result<(f32, f32), overlay::Error> {
    let width = overlay::row_width(parts, REST_SIZE)?;
    Ok((MARGIN + width / 2.0, rest_row()))
}

/// Where a row of `parts` rests at the bottom right.
fn rest_right(parts: &[Part]) -> Result<(f32, f32), overlay::Error> {
    let width = overlay::row_width(parts, REST_SIZE)?;
    Ok((screen(SCREEN.0) - MARGIN - width / 2.0, rest_row()))
}

/// The middle of the row along the bottom edge.
fn rest_row() -> f32 {
    screen(SCREEN.1) - MARGIN - ROW_HEIGHT * REST_SIZE / 2.0
}

impl Scene {
    /// How many frames the video runs at `fps`.
    #[must_use]
    pub fn frames(&self, fps: u32) -> u32 {
        let frames = self.end.as_micros() * u128::from(fps) / 1_000_000;
        u32::try_from(frames).unwrap_or(u32::MAX)
    }

    /// What frame `frame` shows at `fps`: the focus of the moments, the elements at rest, then the moments.
    #[must_use]
    pub fn look(&self, frame: u32, fps: u32) -> Look {
        let t = Duration::from_secs(1) * frame / fps.max(1);
        let mut look = Look::default();
        // Lay each element at rest first, so moments in the centre come on top
        for element in self.titles.iter().chain(&self.effects) {
            // Show the element while it appears, rests and fades
            if let Some(row) = element.row(t) {
                look.rows.push(row);
            }
        }
        let mut focus: f32 = 0.0;
        // Lay each moment that shows
        for moment in &self.moments {
            // Pass over a moment before or after it shows
            if t < moment.start || t >= moment.start + moment.length {
                continue;
            }
            let since = t.saturating_sub(moment.start);
            let appear = progress(since, APPEAR);
            let leave = progress(
                since.saturating_sub(moment.length.saturating_sub(SETTLE)),
                SETTLE,
            );
            focus = focus.max(appear * (1.0 - leave));
            let grown = lerp(GROW_FROM, 1.0, appear) * ANNOUNCE_SIZE;
            let count = moment.rows.len();
            // Lay each row of the moment
            for (index, parts) in moment.rows.iter().enumerate() {
                let centre = (screen(SCREEN.0) / 2.0, column(index, count));
                // Move a title to its resting place and fade every other row in place
                let row = match moment.rest {
                    // Glide the title towards its place, shrinking as it goes
                    Some(rest) => row(
                        parts,
                        (lerp(centre.0, rest.0, leave), lerp(centre.1, rest.1, leave)),
                        lerp(grown, REST_SIZE, leave),
                        appear,
                    ),
                    // Fade the others where they stand
                    None => row(parts, centre, grown, appear * (1.0 - leave)),
                };
                look.rows.push(row);
            }
        }
        look.focus = level(focus);
        look
    }
}

impl Resting {
    /// The element's row at `t`, if it shows then.
    fn row(&self, t: Duration) -> Option<Row> {
        // Show from its start until its fade ends
        if t < self.from || t >= self.until + FADE {
            return None;
        }
        // Rise in from the start for an element that rises, and show the others fully
        let appear = if self.rises {
            progress(t.saturating_sub(self.from), APPEAR)
        } else {
            1.0
        };
        let fade = progress(t.saturating_sub(self.until), FADE);
        let centre = (self.centre.0, self.centre.1 + RISE * (1.0 - appear));
        Some(row(&self.parts, centre, REST_SIZE, appear * (1.0 - fade)))
    }
}

/// A row of `parts` centred on `centre` at text size `size` and opacity `alpha`, rounded so frames that look
/// alike compare equal.
fn row(parts: &[Part], centre: (f32, f32), size: f32, alpha: f32) -> Row {
    Row {
        parts: parts.to_vec(),
        centre: (pixel(centre.0), pixel(centre.1)),
        size: tenths(size),
        alpha: level(alpha),
    }
}

/// The middle of row `index` of `count` stacked in the screen's centre at the announcing size.
fn column(index: usize, count: usize) -> f32 {
    let height = ROW_HEIGHT * ANNOUNCE_SIZE;
    let gap = ROW_GAP * ANNOUNCE_SIZE;
    let count = screen(u32::try_from(count).unwrap_or(1));
    let index = screen(u32::try_from(index).unwrap_or(0));
    let total = count * height + (count - 1.0) * gap;
    (screen(SCREEN.1) - total) / 2.0 + height / 2.0 + index * (height + gap)
}

/// How far an ease of `length` has come after `elapsed`: ease-in-out cubic, from 0 to 1.
fn progress(elapsed: Duration, length: Duration) -> f32 {
    let t = (elapsed.as_secs_f32() / length.as_secs_f32().max(f32::EPSILON)).clamp(0.0, 1.0);
    // Speed up through the first half and slow down through the second
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// A screen size in pixels as a float.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "screen sizes are small integers"
)]
fn screen(value: u32) -> f32 {
    value as f32
}

/// A coordinate rounded to a whole pixel.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "coordinates lie near the screen, far within i32's range"
)]
fn pixel(value: f32) -> i32 {
    value.round() as i32
}

/// A text size in tenths of a pixel.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the size is clamped to u16's range first"
)]
fn tenths(size: f32) -> u16 {
    (size * 10.0).round().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// A fraction from 0 to 1 as a level from 0 to 255.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the level is clamped to a byte's range first"
)]
fn level(fraction: f32) -> u8 {
    (fraction * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{CAPTION, CAPTURE, CHAPTER, OTHER_CHAPTER};
    use crate::pace::Pace;
    use crate::warp::{CaptionEntry, KeyEntry, MarkEntry, TextEntry, ZoomEntry};

    const FPS: u32 = 30;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A timeline from 0 s to 100 s.
    fn timeline() -> TimelineFile {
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

    fn key(at: Duration, label: &str) -> KeyEntry {
        KeyEntry {
            at,
            labels: vec![label.into()],
        }
    }

    fn chapter(text: &str, start: u64, end: u64) -> TextEntry {
        TextEntry {
            text: text.into(),
            start: secs(start),
            end: secs(end),
        }
    }

    /// The scene of `file` with its moments, and the timing they make.
    fn built(file: &TimelineFile) -> Scene {
        let moments = moments(file, Duration::ZERO);
        let timing = Timing::new(
            warp::spans(&file.warps, Duration::ZERO),
            holds(&moments),
            crate::recorder::FPS,
        );
        scene(file, &file.warps, &moments, &timing, Duration::ZERO).unwrap()
    }

    /// The frame shown at `t`.
    fn frame(t: Duration) -> u32 {
        u32::try_from(t.as_millis() * u128::from(FPS) / 1000).unwrap()
    }

    /// The labels of each row on the frame at `t`.
    fn texts(scene: &Scene, t: Duration) -> Vec<Vec<String>> {
        scene
            .look(frame(t), FPS)
            .rows
            .iter()
            .map(|row| {
                row.parts
                    .iter()
                    // Name each part by its text, or an icon by its name
                    .map(|part| match part {
                        Part::Label(text) | Part::Key(text) | Part::Unit(text) => text.clone(),
                        Part::Icon(icon) => format!("{icon:?}"),
                    })
                    .collect()
            })
            .collect()
    }

    /// A timeline with a caption, a shortcut pressed right after it, and a lone shortcut later.
    fn captioned_shortcuts() -> TimelineFile {
        let mut file = timeline();
        file.captions = vec![CaptionEntry {
            text: CAPTION.into(),
            at: secs(10),
        }];
        file.keys = vec![key(ms(10_300), "⌘"), key(secs(30), "⏎")];
        file
    }

    /// The scene of a timeline with one chapter's title.
    fn titled() -> Scene {
        let mut file = timeline();
        file.chapters = vec![chapter(CHAPTER, 0, 50)];
        built(&file)
    }

    /// The scene of a timeline with a caption and the shortcut pressed right after it.
    fn captioned() -> Scene {
        let mut file = timeline();
        file.captions = vec![CaptionEntry {
            text: CAPTION.into(),
            at: secs(10),
        }];
        file.keys = vec![key(ms(10_200), "⌘")];
        built(&file)
    }

    /// The scene of a timeline with a chapter and a caption at the same instant.
    fn same_instant() -> Scene {
        let mut file = timeline();
        file.chapters = vec![chapter(CHAPTER, 0, 100)];
        file.captions = vec![CaptionEntry {
            text: CAPTION.into(),
            at: Duration::ZERO,
        }];
        built(&file)
    }

    /// The scene of a timeline with a speed-up, a zoom in and a zoom back out.
    fn with_effects() -> Scene {
        let mut file = timeline();
        file.warps = vec![WarpEntry {
            start: secs(10),
            end: secs(19),
            length: ms(500),
        }];
        file.zooms = vec![
            ZoomEntry {
                at: secs(30),
                x: 960,
                y: 60,
                percent: 200,
            },
            ZoomEntry {
                at: secs(40),
                x: 960,
                y: 540,
                percent: 100,
            },
        ];
        built(&file)
    }

    /// A timeline whose first chapter returns after another.
    fn returning_chapter() -> TimelineFile {
        let mut file = timeline();
        file.chapters = vec![
            chapter(CHAPTER, 0, 20),
            chapter(OTHER_CHAPTER, 20, 40),
            chapter(CHAPTER, 40, 60),
        ];
        file
    }

    // A caption joins the shortcut pressed right after it into one moment.
    #[test]
    fn captions_take_the_shortcut_right_after_them() {
        let file = captioned_shortcuts();

        let moments = moments(&file, Duration::ZERO);

        assert_eq!(moments.len(), 2);
        assert_eq!(
            moments[0].rows,
            [
                vec![Part::Label(CAPTION.into())],
                vec![Part::Key("⌘".into())]
            ]
        );
    }

    // A lone shortcut holds the video on its own.
    #[test]
    fn a_lone_shortcut_holds_on_its_own() {
        let file = captioned_shortcuts();

        let moments = moments(&file, Duration::ZERO);

        assert_eq!(
            (moments[1].at, moments[1].rows.clone()),
            (secs(30), vec![vec![Part::Key("⏎".into())]])
        );
    }

    // Captions and shortcuts hold the video for the pace's caption hold.
    #[test]
    fn captions_and_shortcuts_hold_for_the_caption_pace() {
        let file = captioned_shortcuts();

        let moments = moments(&file, Duration::ZERO);

        assert!(moments
            .iter()
            .all(|moment| moment.length == Pace::default().caption));
    }

    // Shortcuts pressed within a warp hold nothing, since the warp plays them too fast to follow.
    #[test]
    fn shortcuts_within_warps_hold_nothing() {
        let mut file = timeline();
        file.warps = vec![WarpEntry {
            start: secs(10),
            end: secs(70),
            length: secs(6),
        }];
        file.keys = vec![key(secs(30), "x")];

        let moments = moments(&file, Duration::ZERO);

        assert_eq!(moments, Vec::<Moment>::new());
    }

    // A chapter's title holds the video in focus, large at the centre.
    #[test]
    fn a_title_announces_in_focus_at_the_centre() {
        let scene = titled();

        let held = scene.look(frame(ms(1000)), FPS);

        assert_eq!(held.focus, 255);
        assert_eq!(held.rows[0].centre.0, 960);
        assert_eq!(held.rows[0].size, 640);
    }

    // A chapter's title glides to the bottom left and rests there small, with the video back in view.
    #[test]
    fn a_title_rests_at_the_bottom_left() {
        let scene = titled();

        let resting = scene.look(frame(secs(10)), FPS);

        assert_eq!(resting.focus, 0);
        assert_eq!(resting.rows[0].size, 300);
        assert!(resting.rows[0].centre.0 < 400, "{:?}", resting.rows[0]);
        assert!(resting.rows[0].centre.1 > 980, "{:?}", resting.rows[0]);
    }

    // The video runs the title's hold longer.
    #[test]
    fn a_title_lengthens_the_video_by_its_hold() {
        let scene = titled();

        let end = scene.end;

        assert_eq!(end, secs(102));
    }

    // A chapter's title leaves once its chapter ends.
    #[test]
    fn a_title_leaves_with_its_chapter() {
        let scene = titled();

        let shown = texts(&scene, secs(60));

        assert_eq!(shown, Vec::<Vec<String>>::new());
    }

    // A caption shows in focus at the centre with its keycaps under it.
    #[test]
    fn a_caption_shows_above_its_keycaps() {
        let scene = captioned();

        let held = scene.look(frame(ms(10_800)), FPS);

        assert_eq!(held.focus, 255);
        assert_eq!(held.rows.len(), 2);
        assert!(held.rows[0].centre.1 < held.rows[1].centre.1);
        assert!(held.rows.iter().all(|row| row.centre.0 == 960));
        assert_eq!(
            texts(&scene, ms(10_800)),
            [vec![CAPTION.to_owned()], vec!["⌘".to_owned()]]
        );
    }

    // A caption fades where it stands once its hold ends.
    #[test]
    fn a_caption_fades_where_it_stands() {
        let scene = captioned();

        let after = scene.look(frame(ms(12_000)), FPS);

        assert_eq!(after.rows, Vec::<Row>::new());
    }

    // Two moments at one instant play one after the other.
    #[test]
    fn moments_at_one_instant_play_in_turn() {
        let scene = same_instant();

        let first = texts(&scene, secs(1));
        let caption = texts(&scene, ms(2_800));

        assert_eq!(first, [vec![CHAPTER.to_owned()]]);
        assert!(caption.contains(&vec![CAPTION.to_owned()]), "{caption:?}");
    }

    // Two moments at one instant each add their own hold to the video.
    #[test]
    fn moments_at_one_instant_each_hold() {
        let scene = same_instant();

        let end = scene.end;

        // The title's two seconds, then the caption's 1.75 s as the 53 whole frames the video holds
        assert_eq!(end, secs(102) + Duration::from_secs(53) / FPS);
    }

    // A speed-up shows its real time.
    #[test]
    fn a_speed_up_shows_its_real_time() {
        let scene = with_effects();

        let shown = texts(&scene, ms(10_400));

        assert_eq!(shown, [vec!["FastForward".to_owned(), "9 s".to_owned()]]);
    }

    // The next effect replaces the one before it.
    #[test]
    fn the_next_effect_replaces_the_last() {
        let scene = with_effects();

        let shown = texts(&scene, secs(25));

        assert_eq!(shown, [vec!["ZoomIn".to_owned(), "2×".to_owned()]]);
    }

    // An effect shows at the bottom right with the video in view.
    #[test]
    fn an_effect_shows_at_the_bottom_right() {
        let scene = with_effects();

        let zoomed = scene.look(frame(secs(25)), FPS);

        assert!(zoomed.rows[0].centre.0 > 1700, "{:?}", zoomed.rows[0]);
        assert_eq!(zoomed.focus, 0);
    }

    // A zoom back to the full screen clears the effect row.
    #[test]
    fn a_zoom_to_the_full_screen_clears_the_effect() {
        let scene = with_effects();

        let shown = texts(&scene, secs(40));

        assert_eq!(shown, Vec::<Vec<String>>::new());
    }

    // An effect shorter than a second still shows a second, then the next one takes its place.
    #[test]
    fn effects_show_a_second_at_the_least() {
        let mut file = timeline();
        file.warps = vec![
            WarpEntry {
                start: secs(10),
                end: secs(17),
                length: ms(200),
            },
            WarpEntry {
                start: secs(17),
                end: secs(20),
                length: ms(200),
            },
        ];

        let scene = built(&file);

        assert_eq!(
            texts(&scene, ms(10_900)),
            [vec!["FastForward".to_owned(), "7 s".to_owned()]]
        );
        assert_eq!(
            texts(&scene, ms(11_500)),
            [vec!["FastForward".to_owned(), "3 s".to_owned()]]
        );
    }

    // A chapter that returns keeps the moment of its first appearance alone.
    #[test]
    fn a_returning_chapter_keeps_one_moment() {
        let file = returning_chapter();

        let moments = moments(&file, Duration::ZERO);

        assert_eq!(moments.len(), 2);
    }

    // A chapter that returns shows its title in place, with the video in view.
    #[test]
    fn a_returning_chapter_appears_in_place() {
        let file = returning_chapter();

        let scene = built(&file);

        let back = scene.look(frame(secs(50)), FPS);
        assert_eq!(back.focus, 0);
        assert_eq!(texts(&scene, secs(50)), [vec![CHAPTER.to_owned()]]);
    }
}
