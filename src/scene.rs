//! What the bar and the chapter cards show, and when, in the final video's time: chapters, comments, effects
//! and shortcuts each keep their own zone of one bar. A new chapter first shows on a card while the video holds.

use std::time::Duration;

use crate::overlay::{Icon, Run};
use crate::warp::{self, Hold, TimelineFile, Timing, WarpEntry, KEY_SHOWN};

/// Presses closer together than this share the bar's shortcut zone.
pub const KEY_JOIN: Duration = Duration::from_millis(1000);
/// The most presses the zone shows. Older ones drop out.
pub const KEY_GROUPS: usize = 6;

/// What the bar shows at one moment, zone by zone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarState {
    /// Where we are.
    pub chapter: Option<String>,
    /// What to notice now.
    pub comment: Option<String>,
    /// The running speed-up and zoom, each as runs.
    pub effects: Vec<Vec<Run>>,
    /// The latest shortcuts, one group of keycaps per press.
    pub keys: Vec<Vec<String>>,
}

impl BarState {
    /// Whether every zone of the bar is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chapter.is_none()
            && self.comment.is_none()
            && self.effects.is_empty()
            && self.keys.is_empty()
    }
}

/// What lies over the video for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Show {
    /// The bar.
    Bar(BarState),
    /// A new chapter's card over the dimmed screen, while the video holds.
    Card(String),
}

/// What lies over the video from `from` until `until`, in the video's time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// When it starts.
    pub from: Duration,
    /// When it ends.
    pub until: Duration,
    /// What shows.
    pub show: Show,
}

/// The holds that cards add: one of `card` where each chapter first starts, on the clock of a capture whose
/// first frame carries `start`.
#[must_use]
pub fn card_holds(timeline: &TimelineFile, start: Duration, card: Duration) -> Vec<Hold> {
    // Keep the video running when cards are off
    if card.is_zero() {
        return Vec::new();
    }
    first_chapters(timeline)
        .map(|chapter| Hold {
            at: chapter.start.saturating_sub(start),
            length: card,
        })
        .collect()
}

/// Each chapter the first time its title shows. A title resuming after another continues its chapter.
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

/// One thing the bar or a card shows over a stretch of the video.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Chapter(String),
    Comment(String),
    /// An effect, ordered speed-up first.
    Effect(u8, Vec<Run>),
    Keys(Vec<Vec<String>>),
    Card(String),
}

/// What lies over the video of a capture whose first frame carries `start`, frame by frame: a card while a new
/// chapter's hold lasts, else the bar while it has something to show. `warps` are the visible ones, `timing`
/// maps the capture to the video, and everything ends by the recording's end.
#[must_use]
pub fn frames(
    timeline: &TimelineFile,
    warps: &[WarpEntry],
    timing: &Timing,
    start: Duration,
    card: Duration,
) -> Vec<Frame> {
    let out = |t: Duration| timing.output(t.saturating_sub(start));
    let end = out(warp::end_of(timeline));
    let mut parts: Vec<(Duration, Duration, Part)> = Vec::new();
    // Show every chapter title in the bar while it lasts
    for chapter in &timeline.chapters {
        parts.push((
            out(chapter.start),
            out(chapter.end),
            Part::Chapter(chapter.text.clone()),
        ));
    }
    // Show a card where each chapter first starts when cards are on
    if !card.is_zero() {
        // Hold a card for the length of its hold
        for chapter in first_chapters(timeline) {
            let from = out(chapter.start);
            parts.push((
                from,
                from.saturating_add(card),
                Part::Card(chapter.text.clone()),
            ));
        }
    }
    // Show every comment while it lasts
    for comment in &timeline.comments {
        parts.push((
            out(comment.start),
            out(comment.end),
            Part::Comment(comment.text.clone()),
        ));
    }
    // Caption every visible warp with its speed-up
    for warp in warps {
        let real = warp.end.saturating_sub(warp.start);
        let runs = warp::caption(&warp.label, real);
        parts.push((out(warp.start), out(warp.end), Part::Effect(0, runs)));
    }
    let zooms = &timeline.zooms;
    let ends = zooms
        .iter()
        .skip(1)
        .map(|next| next.at)
        .chain([warp::end_of(timeline)]);
    // Follow each zoom level until the next one takes over
    for (zoom, until) in zooms.iter().zip(ends) {
        // Caption the stretches zoomed in
        if zoom.percent > 100 {
            let runs = vec![
                Run::Icon(Icon::ZoomIn),
                Run::Text(format!("  {}×", warp::factor(zoom.percent))),
            ];
            parts.push((out(zoom.at), out(until), Part::Effect(1, runs)));
        }
    }
    // Show the presses outside warps, since those within one would merely flash
    let presses: Vec<(Duration, &Vec<String>)> = timeline
        .keys
        .iter()
        .filter(|key| !warps.iter().any(|w| w.start <= key.at && key.at < w.end))
        .map(|key| (out(key.at), &key.labels))
        .collect();
    parts.extend(key_groups(&presses));
    // End every part by the recording's end
    for part in &mut parts {
        part.1 = part.1.min(end);
    }
    parts.retain(|(from, until, _)| from < until);

    let mut cuts: Vec<Duration> = parts
        .iter()
        .flat_map(|(from, until, _)| [*from, *until])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut frames: Vec<Frame> = Vec::new();
    // Compose a frame for each stretch between two cuts
    for (&from, &until) in cuts.iter().zip(cuts.iter().skip(1)) {
        let active: Vec<&Part> = parts
            .iter()
            .filter(|(start, stop, _)| *start <= from && until <= *stop)
            .map(|(_, _, part)| part)
            .collect();
        // Pass over empty stretches
        let Some(show) = compose(&active) else {
            continue;
        };
        // Extend the last frame when it shows the same, and start a new one otherwise
        match frames.last_mut() {
            Some(last) if last.until == from && last.show == show => last.until = until,
            _ => frames.push(Frame { from, until, show }),
        }
    }
    frames
}

/// What the parts active together show: a card above all, else the bar if it has anything.
fn compose(active: &[&Part]) -> Option<Show> {
    // Let a card cover everything else
    if let Some(title) = active.iter().find_map(|part| match part {
        Part::Card(title) => Some(title.clone()),
        _ => None,
    }) {
        return Some(Show::Card(title));
    }
    let mut bar = BarState::default();
    let mut effects: Vec<(u8, Vec<Run>)> = Vec::new();
    // Place each part in its zone of the bar
    for part in active {
        // Fill the zone the part belongs to
        match part {
            Part::Chapter(text) => bar.chapter = Some(text.clone()),
            Part::Comment(text) => bar.comment = Some(text.clone()),
            Part::Effect(order, runs) => effects.push((*order, runs.clone())),
            Part::Keys(groups) => bar.keys.clone_from(groups),
            Part::Card(_) => {}
        }
    }
    effects.sort_by_key(|(order, _)| *order);
    bar.effects = effects.into_iter().map(|(_, runs)| runs).collect();
    (!bar.is_empty()).then_some(Show::Bar(bar))
}

/// The shortcut zone's contents over time: each press joins the presses less than [`KEY_JOIN`] before it, up
/// to [`KEY_GROUPS`], and shows for [`KEY_SHOWN`] or until the next press, whichever comes first.
fn key_groups(presses: &[(Duration, &Vec<String>)]) -> Vec<(Duration, Duration, Part)> {
    let mut groups = Vec::new();
    let mut group_start = 0;
    let mut before: Option<Duration> = None;
    // Show each press along with the recent ones it joins
    for (index, (at, _)) in presses.iter().enumerate() {
        // Start a new group after a pause
        if before.is_some_and(|before| at.saturating_sub(before) >= KEY_JOIN) {
            group_start = index;
        }
        before = Some(*at);
        let first = group_start.max((index + 1).saturating_sub(KEY_GROUPS));
        let shown: Vec<Vec<String>> = presses
            .get(first..=index)
            .unwrap_or_default()
            .iter()
            .map(|(_, labels)| (*labels).clone())
            .collect();
        let shown_until = at.saturating_add(KEY_SHOWN);
        let end = presses
            .get(index + 1)
            .map_or(shown_until, |(next, _)| shown_until.min(*next));
        groups.push((*at, end, Part::Keys(shown)));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::BarSettings;
    use crate::fixture::{CAPTURE, CHAPTER, COMMENT, LABEL, OTHER_CHAPTER};
    use crate::warp::{KeyEntry, MarkEntry, Span, TextEntry, ZoomEntry};

    /// A span of whole seconds.
    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// A span of milliseconds.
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
            comments: Vec::new(),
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
            bar: BarSettings::default(),
        }
    }

    /// A text shown between two moments in whole seconds.
    fn text(text: &str, start: u64, end: u64) -> TextEntry {
        TextEntry {
            text: text.into(),
            start: secs(start),
            end: secs(end),
        }
    }

    /// A press of the single key with the label at the moment.
    fn key(at: Duration, label: &str) -> KeyEntry {
        KeyEntry {
            at,
            labels: vec![label.into()],
        }
    }

    /// The bar the frame shows, which a test expects in place of a card.
    fn bar(frame: &Frame) -> &BarState {
        // Take the bar and fail on a card
        match &frame.show {
            Show::Bar(bar) => bar,
            Show::Card(title) => panic!("a card for {title}"),
        }
    }

    /// The frames of the timeline at its own pace, without speed-ups, holds or cards.
    fn plain(file: &TimelineFile) -> Vec<Frame> {
        let timing = Timing::default();
        frames(file, &file.warps, &timing, Duration::ZERO, Duration::ZERO)
    }

    // Each kind of overlay keeps its own zone of the bar, and the bar goes once all zones are empty.
    #[test]
    fn each_kind_keeps_its_zone() {
        let mut file = timeline();
        file.chapters = vec![text(CHAPTER, 0, 50)];
        file.comments = vec![text(COMMENT, 10, 20)];
        file.zooms = vec![
            ZoomEntry {
                at: secs(15),
                x: 1,
                y: 1,
                percent: 150,
            },
            ZoomEntry {
                at: secs(30),
                x: 960,
                y: 540,
                percent: 100,
            },
        ];
        file.keys = vec![key(secs(16), "a")];
        let frames = plain(&file);
        let at = |t: u64| {
            frames
                .iter()
                .find(|f| f.from <= secs(t) && secs(t) < f.until)
                .map(bar)
        };
        let busy = at(16).unwrap();
        assert_eq!(busy.chapter.as_deref(), Some(CHAPTER));
        assert_eq!(busy.comment.as_deref(), Some(COMMENT));
        assert_eq!(
            busy.effects,
            [vec![Run::Icon(Icon::ZoomIn), Run::Text("  1.5×".into())]]
        );
        assert_eq!(busy.keys, [vec!["a".to_owned()]]);
        assert_eq!(
            at(40).unwrap(),
            &BarState {
                chapter: Some(CHAPTER.into()),
                ..BarState::default()
            }
        );
        assert!(at(60).is_none(), "the bar goes once it has nothing");
    }

    // Presses close together share the keys zone for a moment.
    #[test]
    fn presses_close_together_share_the_zone_for_a_moment() {
        let mut file = timeline();
        file.keys = vec![key(secs(10), "a"), key(ms(10_500), "b"), key(secs(20), "c")];
        let groups: Vec<(Duration, Duration, usize)> = plain(&file)
            .iter()
            .map(|f| (f.from, f.until, bar(f).keys.len()))
            .collect();
        assert_eq!(
            groups,
            [
                (secs(10), ms(10_500), 1),
                (ms(10_500), secs(12), 2),
                (secs(20), ms(21_500), 1)
            ]
        );
    }

    // A new chapter shows on a card while the video holds, and a resumed chapter continues straight in the bar.
    #[test]
    fn a_new_chapter_shows_on_a_card_while_the_video_holds() {
        let mut file = timeline();
        file.chapters = vec![
            text(CHAPTER, 0, 10),
            text(OTHER_CHAPTER, 10, 20),
            text(CHAPTER, 20, 30),
        ];
        let holds = card_holds(&file, Duration::ZERO, secs(2));
        // Continue the first chapter on its return, straight in the bar
        assert_eq!(
            holds,
            [
                Hold {
                    at: secs(0),
                    length: secs(2)
                },
                Hold {
                    at: secs(10),
                    length: secs(2)
                }
            ]
        );
        let timing = Timing {
            spans: Vec::new(),
            holds,
        };
        let frames = frames(&file, &[], &timing, Duration::ZERO, secs(2));
        let shows: Vec<(Duration, Duration, String)> = frames
            .iter()
            .map(|f| {
                // Name the card's title or the bar's chapter
                let what = match &f.show {
                    Show::Card(title) => format!("card {title}"),
                    Show::Bar(bar) => format!("bar {}", bar.chapter.clone().unwrap_or_default()),
                };
                (f.from, f.until, what)
            })
            .collect();
        assert_eq!(
            shows,
            [
                (secs(0), secs(2), format!("card {CHAPTER}")),
                (secs(2), secs(12), format!("bar {CHAPTER}")),
                (secs(12), secs(14), format!("card {OTHER_CHAPTER}")),
                (secs(14), secs(24), format!("bar {OTHER_CHAPTER}")),
                (secs(24), secs(34), format!("bar {CHAPTER}")),
            ]
        );
        assert_eq!(card_holds(&file, Duration::ZERO, Duration::ZERO), []);
    }

    // A speed-up shows in the effects zone and hides the presses within it.
    #[test]
    fn a_speed_up_shows_in_the_effects_zone_and_hides_presses() {
        let mut file = timeline();
        file.warps = vec![WarpEntry {
            label: LABEL.into(),
            start: secs(10),
            end: secs(70),
            length: secs(6),
        }];
        file.keys = vec![key(secs(30), "x")];
        let timing = Timing {
            spans: warp::spans(&file.warps, Duration::ZERO),
            holds: Vec::new(),
        };
        let frames = frames(&file, &file.warps, &timing, Duration::ZERO, Duration::ZERO);
        assert_eq!(frames.len(), 1, "{frames:?}");
        assert_eq!((frames[0].from, frames[0].until), (secs(10), secs(16)));
        assert_eq!(bar(&frames[0]).effects, [warp::caption(LABEL, secs(60))]);
        assert_eq!(bar(&frames[0]).keys, Vec::<Vec<String>>::new());
    }

    // Holds and speed-ups shift later moments by the time they add or take away.
    #[test]
    fn holds_push_later_moments_back() {
        let mut file = timeline();
        file.comments = vec![text("after", 20, 30)];
        let timing = Timing {
            spans: vec![Span {
                start: secs(40),
                end: secs(50),
                length: secs(10),
            }],
            holds: vec![Hold {
                at: secs(10),
                length: secs(3),
            }],
        };
        let frames = frames(&file, &[], &timing, Duration::ZERO, Duration::ZERO);
        assert_eq!((frames[0].from, frames[0].until), (secs(23), secs(33)));
    }

    // Every overlay ends with the recording.
    #[test]
    fn nothing_outlasts_the_recording() {
        let mut file = timeline();
        file.keys = vec![key(secs(99), "a"), key(secs(101), "b")];
        let frames = plain(&file);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].until, secs(100));
    }
}
