//! Ties parsing, desktop playback and recording together.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Duration;

use crate::cli::Args;
use crate::desktop::Desktop;
use crate::pace::{Pace, Still};
use crate::platform::{Platform, Recorder, Shortcut};
use crate::recorder::FPS;
use crate::{desktop, edit, overlay, platform, recorder, scene, still, tape, warp};

/// Why a recording failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    /// An unreadable tape file.
    Read {
        /// The tape path.
        path: PathBuf,
        /// The I/O error.
        detail: String,
    },
    /// The tape or edit file is invalid.
    Parse {
        /// The file's path.
        path: PathBuf,
        /// What is wrong, and where.
        error: tape::ParseError,
    },
    /// A failure creating a directory: the output directory, or one for render's intermediate files.
    CreateDir {
        /// The directory.
        path: PathBuf,
        /// The I/O error.
        detail: String,
    },
    /// Driving the desktop failed.
    Desktop(desktop::Error),
    /// Recording failed.
    Record(recorder::Error),
    /// A failure building the warp graph.
    Warp(warp::Error),
    /// Drawing an overlay image failed.
    Overlay(overlay::Error),
    /// Rendering the warped video failed.
    Render(recorder::Error),

    /// A failure reading or writing a timeline file.
    Timeline {
        /// The timeline path.
        path: PathBuf,
        /// What went wrong.
        detail: String,
    },
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Describe the failure, naming the file at fault where there is one
        match self {
            Self::Read { path, detail } => write!(f, "cannot read {}: {detail}", path.display()),
            // Write `path:line:column: message`, the shape editors and terminals link to
            Self::Parse { path, error } => match &error.at {
                tape::Where::Position { line, column } => {
                    write!(f, "{}:{line}:{column}: {}", path.display(), error.message)
                }
                tape::Where::Step(_) | tape::Where::Document => {
                    write!(f, "{}: {error}", path.display())
                }
            },
            Self::CreateDir { path, detail } => {
                write!(f, "cannot create {}: {detail}", path.display())
            }
            Self::Desktop(error) => error.fmt(f),
            Self::Record(error) => error.fmt(f),
            Self::Warp(error) => error.fmt(f),
            Self::Overlay(error) => error.fmt(f),
            Self::Render(error) => write!(f, "rendering warps failed: {error}"),
            Self::Timeline { path, detail } => {
                write!(f, "timeline {}: {detail}", path.display())
            }
        }
    }
}

impl std::error::Error for AppError {}

impl From<desktop::Error> for AppError {
    fn from(error: desktop::Error) -> Self {
        Self::Desktop(error)
    }
}

impl From<recorder::Error> for AppError {
    fn from(error: recorder::Error) -> Self {
        Self::Record(error)
    }
}

/// Validates each tape and its edit file by reading and parsing them, returning one error per invalid tape.
#[must_use]
pub fn check(tapes: &[PathBuf]) -> Vec<AppError> {
    tapes
        .iter()
        .filter_map(|path| load(path).and_then(|tape| load_edit(path, &tape)).err())
        .collect()
}

/// Reads and parses the tape at `path`.
fn load(path: &Path) -> Result<tape::Tape, AppError> {
    parse_file(path, tape::parse)
}

/// Reads the edit file the tape at `path` names, if any, and checks it against the tape's marks, returning its
/// path.
fn load_edit(path: &Path, tape: &tape::Tape) -> Result<Option<PathBuf>, AppError> {
    // Pass when the tape stands alone
    let Some(name) = &tape.edit else {
        return Ok(None);
    };
    let edit_path = path.parent().unwrap_or(Path::new(".")).join(name);
    let edit = parse_file(&edit_path, edit::parse)?;
    edit::check(&edit, tape).map_err(|error| AppError::Parse {
        path: edit_path.clone(),
        error,
    })?;
    Ok(Some(edit_path))
}

/// Reads the file at `path` and parses it with `parse`.
fn parse_file<T>(
    path: &Path,
    parse: fn(&str) -> Result<T, tape::ParseError>,
) -> Result<T, AppError> {
    let source = fs::read_to_string(path).map_err(|e| AppError::Read {
        path: path.to_owned(),
        detail: e.to_string(),
    })?;
    parse(&source).map_err(|error| AppError::Parse {
        path: path.to_owned(),
        error,
    })
}

/// The names of the app launchers on screen, the names `launcher:` targets take.
///
/// # Errors
///
/// An OS taperec drives nothing on yet, missing access to the desktop, or a failed query.
pub fn launchers() -> Result<Vec<String>, AppError> {
    let mut desktop = platform::desktop()?;
    Ok(desktop
        .launchers()?
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

/// Plays `args.tape` while recording it and returns the video path.
///
/// # Errors
///
/// Fails before recording on a bad tape or an OS taperec records nothing on yet. A failed step aborts the
/// recording.
pub fn record(args: &Args) -> Result<PathBuf, AppError> {
    let tape = load(&args.tape)?;
    let edit = load_edit(&args.tape, &tape)?;
    let platform = platform::desktop()?;
    let mut recorder = platform::recorder(args.recorder)?;
    fs::create_dir_all(&args.out_dir).map_err(|e| AppError::CreateDir {
        path: args.out_dir.clone(),
        detail: e.to_string(),
    })?;

    let path = args.out_dir.join(tape.output.as_str());
    // Keep the raw capture and timeline next to the video for `taperec render`
    let stem = tape.output.as_str().trim_end_matches(".mp4");
    let video = format!("{stem}.raw.{}", recorder.raw_extension());
    let raw = args.out_dir.join(&video);
    let mut desktop = Desktop::new(platform);
    let marks = capture(
        &tape,
        &mut desktop,
        &mut recorder,
        &raw,
        args.failshot.as_deref(),
    )?;
    let timeline_path = args.out_dir.join(format!("{stem}.timeline.yaml"));
    save_timeline(&timeline_path, &video, tape.pace, marks)?;
    render(&timeline_path, &path, edit.as_deref())?;
    Ok(path)
}

/// Plays `tape` on `desktop` while `recorder` captures it into `raw`, returning the warps and chapters on the
/// capture's clock.
///
/// A failing step saves a screenshot to `failshot`, aborts capture and ends the recording.
///
/// # Errors
///
/// The first step or capture failure.
pub fn capture<P: Platform, R: Recorder>(
    tape: &tape::Tape,
    desktop: &mut Desktop<P>,
    recorder: &mut R,
    raw: &Path,
    failshot: Option<&str>,
) -> Result<warp::Marks, AppError> {
    recorder.start(raw)?;
    let mut timeline = warp::Timeline::default();
    timeline.moment(tape::MarkName::START, recorder.clock(), None, None);
    // Play each step and note on the timeline when it happens
    for step in &tape.steps {
        // Stamp marks on the clock the capture stamps its frames with
        let at = recorder.clock();
        timeline.mark(step, at);
        // Show the keys of steps that press a shortcut
        let shortcut = match step {
            tape::Step::Key(chord) => Some(Shortcut::Chord(chord)),
            tape::Step::Paste(_) => Some(Shortcut::Paste),
            _ => None,
        };
        // Note the shortcut's keycaps, which its moment shows
        if let Some(shortcut) = shortcut {
            timeline.key(desktop.shortcut_labels(shortcut), at);
        }
        // End the step at once when the recorder stops, and let the recorder's failure explain it
        let played = match step {
            // Start a zoom once its target is found, e.g. a button that appears later
            tape::Step::Zoom(Some((target, scale))) => desktop
                .locate(target, &mut || recorder.check().is_ok())
                .map(|centre| timeline.zoom(Some((centre, scale.percent())), recorder.clock())),
            tape::Step::Zoom(None) => {
                timeline.zoom(None, recorder.clock());
                Ok(())
            }
            // Place a mark with a target once the target is found, like a zoom
            tape::Step::Mark {
                name,
                at: Some(target),
            } => desktop
                .locate(target, &mut || recorder.check().is_ok())
                .map(|found| {
                    let at = recorder.clock();
                    let window = desktop.window_at(found);
                    timeline.moment(name.as_str(), at, Some(found), window);
                }),
            tape::Step::Mark { name, at: None } => {
                timeline.moment(name.as_str(), recorder.clock(), None, None);
                Ok(())
            }
            _ => desktop.play_while(step, &mut || recorder.check().is_ok()),
        };
        let result = recorder
            .check()
            .map_err(AppError::from)
            .and(played.map_err(AppError::from));
        // Save a failshot, abort the capture and report the failure
        if let Err(error) = result {
            // Save the screenshot on a best-effort basis, keeping the step's error as the one reported
            if let Some(path) = failshot {
                let _ = desktop.screenshot(path);
            }
            recorder.abort();
            return Err(error);
        }
    }
    // Let a text still showing last to the end of the capture
    let marks = timeline.finish(recorder.clock());
    recorder.stop()?;
    Ok(marks)
}

/// Writes the timeline file: what capture saw and how the tape paces it, for `render` to build the video from.
fn save_timeline(path: &Path, video: &str, pace: Pace, marks: warp::Marks) -> Result<(), AppError> {
    let warps = marks
        .warps
        .into_iter()
        .map(|span| warp::WarpEntry {
            start: span.start,
            end: span.end,
            length: span.length,
        })
        .collect();
    let chapters = marks
        .chapters
        .into_iter()
        .map(|text| warp::TextEntry {
            text: text.text,
            start: text.start,
            end: text.end,
        })
        .collect();
    let zooms = marks
        .zooms
        .into_iter()
        .map(|zoom| warp::ZoomEntry {
            at: zoom.at,
            x: zoom.x,
            y: zoom.y,
            percent: zoom.percent,
        })
        .collect();
    let moments = marks
        .moments
        .into_iter()
        .map(|moment| warp::MarkEntry {
            name: moment.name,
            at: moment.at,
            x: moment.position.map(|p| p.x),
            y: moment.position.map(|p| p.y),
            window: moment.window.map(|w| warp::WindowEntry {
                x: w.x,
                y: w.y,
                w: w.width,
                h: w.height,
            }),
        })
        .collect();
    let captions = marks
        .captions
        .into_iter()
        .map(|caption| warp::CaptionEntry {
            text: caption.text,
            at: caption.at,
        })
        .collect();
    let keys = marks
        .keys
        .into_iter()
        .map(|key| warp::KeyEntry {
            at: key.at,
            labels: key.labels,
        })
        .collect();
    let sleeps = marks
        .sleeps
        .into_iter()
        .map(|sleep| warp::SleepEntry {
            start: sleep.start,
            end: sleep.end,
        })
        .collect();
    let file = warp::TimelineFile {
        version: crate::version::Version::CURRENT,
        video: video.to_owned(),
        warps,
        chapters,
        captions,
        holds: Vec::new(),
        zooms,
        marks: moments,
        keys,
        sleeps,
        pace,
    };
    let timeline_error = |detail: String| AppError::Timeline {
        path: path.to_owned(),
        detail,
    };
    let text = serde_saphyr::to_string(&file).map_err(|e| timeline_error(e.to_string()))?;
    fs::write(path, text).map_err(|e| timeline_error(e.to_string()))
}

/// Builds the video at `out` from a recording's timeline file and raw capture, with the `edit` file on top if
/// given. It draws its overlays itself and needs only ffmpeg, on any machine.
///
/// # Errors
///
/// An unreadable timeline or edit file, an edit that mismatches the recording's marks, or ffmpeg failing to probe,
/// remux or render.
pub fn render(timeline: &Path, out: &Path, edit: Option<&Path>) -> Result<(), AppError> {
    let timeline_error = |detail: String| AppError::Timeline {
        path: timeline.to_owned(),
        detail,
    };
    let text = fs::read_to_string(timeline).map_err(|e| timeline_error(e.to_string()))?;
    let mut file: warp::TimelineFile =
        serde_saphyr::from_str(&text).map_err(|e| timeline_error(e.to_string()))?;
    // Apply the edit file, its pace in place of the tape's when it names one
    if let Some(path) = edit {
        let parse_error = |error| AppError::Parse {
            path: path.to_owned(),
            error,
        };
        let edit = parse_file(path, edit::parse)?;
        file = edit::apply(&edit, file).map_err(parse_error)?;
    }
    let dir = timeline.parent().unwrap_or(Path::new("."));
    let capture = dir.join(&file.video);
    // Play warps shorter than a frame as normal footage
    let warps = warp::visible(file.warps.clone(), Duration::from_secs(1) / FPS.get());
    let nothing = file.chapters.is_empty()
        && file.captions.is_empty()
        && file.holds.is_empty()
        && file.keys.is_empty()
        && file.zooms.is_empty();
    // Copy the capture as it is when it plays unchanged
    if warps.is_empty() && nothing && file.pace.still == Still::Off {
        return recorder::encode("ffmpeg", &recorder::remux_args(&capture, out), out)
            .map_err(AppError::Render);
    }
    let start = recorder::probe_start("ffprobe", &capture)?;
    let moments = scene::moments(&file, start);
    // Draw the overlays and the zeroed capture fresh for each render, and remove them with it
    let scratch = std::env::temp_dir().join(format!("taperec-render-{}", process::id()));
    fs::create_dir_all(&scratch).map_err(|e| AppError::CreateDir {
        path: scratch.clone(),
        detail: e.to_string(),
    })?;
    let rendered = (|| {
        let zeroed = scratch.join("zeroed.mp4");
        recorder::encode("ffmpeg", &recorder::remux_args(&capture, &zeroed), &zeroed)
            .map_err(AppError::Render)?;
        // Squeeze the still stretches among the visible warps, each a speed-up of its own
        let mut warps = warps.clone();
        warps.extend(still_squeezes(&file, &moments, &zeroed, start)?);
        warps.sort_by_key(|warp| warp.start);
        // Hold the video for each moment that explains, then for the edit's holds, all on the capture's clock
        let mut holds: Vec<warp::Hold> = scene::holds(&moments)
            .into_iter()
            .chain(file.holds.iter().map(|hold| warp::Hold {
                at: hold.at.saturating_sub(start),
                length: hold.length,
            }))
            .collect();
        holds.sort_by_key(|hold| hold.at);
        let timing = warp::Timing::new(warp::spans(&warps, start), holds, FPS);
        let scene = scene::scene(&file, &warps, &moments, &timing, start)?;
        let (paint, mask) = draw_overlays(&scene, &scratch)?;
        let zooms = warp::zoom_views(&file.zooms, start);
        let graph = warp::filter_graph(&timing, &zooms, true).map_err(AppError::Warp)?;
        let lists = warp::LayerLists {
            paint: &paint,
            mask: &mask,
        };
        let args = warp::render_args(&zeroed, Some(lists), &graph, out);
        recorder::encode("ffmpeg", &args, out).map_err(AppError::Render)
    })();
    // Clean up on a best-effort basis, keeping the render's own result as the one reported
    let _ = fs::remove_dir_all(&scratch);
    rendered
}

/// The still stretches of the zeroed capture at `zeroed` squeezed by the timeline's pace, as speed-ups on the
/// capture's clock. The stretches the tape shapes itself play as it shapes them: warps, sleeps, and a moment
/// around each explanation, hold, shortcut and change of view.
fn still_squeezes(
    file: &warp::TimelineFile,
    moments: &[scene::Moment],
    zeroed: &Path,
    start: Duration,
) -> Result<Vec<warp::WarpEntry>, AppError> {
    // Squeeze stills when the pace asks for it, and play them as captured otherwise
    let Still::Squeeze { after, .. } = file.pace.still else {
        return Ok(Vec::new());
    };
    let since = |t: Duration| t.saturating_sub(start);
    let around = |at: Duration| warp::Stretch {
        start: at.saturating_sub(still::LEAD),
        end: at + still::LEAD,
    };
    let kept: Vec<warp::Stretch> = file
        .warps
        .iter()
        .map(|w| warp::Stretch {
            start: since(w.start),
            end: since(w.end),
        })
        .chain(file.sleeps.iter().map(|s| warp::Stretch {
            start: since(s.start),
            end: since(s.end),
        }))
        .chain(moments.iter().map(|moment| around(moment.at)))
        .chain(file.holds.iter().map(|hold| around(since(hold.at))))
        .chain(file.keys.iter().map(|key| around(since(key.at))))
        .chain(file.zooms.iter().map(|zoom| warp::Stretch {
            start: since(zoom.at).saturating_sub(still::LEAD),
            end: since(zoom.at) + warp::ZOOM_EASE + still::LEAD,
        }))
        .collect();
    let end = since(warp::end_of(file));
    let stills = recorder::probe_stills("ffmpeg", zeroed, after, end)?;
    Ok(still::squeezes(&stills, &kept, file.pace.still)
        .into_iter()
        .map(|span| warp::WarpEntry {
            start: start + span.start,
            end: start + span.end,
            length: span.length,
        })
        .collect())
}

/// Draws the overlays of `scene` into `scratch`: each distinct look once, as a paint and a mask image, on every
/// core. Returns the ffconcat lists of the paint and the mask, each joining its images into one stream that
/// shows every look for the frames that show it.
fn draw_overlays(scene: &scene::Scene, scratch: &Path) -> Result<(PathBuf, PathBuf), AppError> {
    let fps = FPS.get();
    // Number each distinct look, the clear one first, so it fills the time after the video
    let mut index: HashMap<overlay::Look, usize> = HashMap::from([(overlay::Look::default(), 0)]);
    let mut looks = vec![overlay::Look::default()];
    let mut runs: Vec<(u32, u32, usize)> = Vec::new();
    // Join the frames that look alike into runs
    for frame in 0..scene.frames(fps) {
        let look = scene.look(frame, fps);
        let number = *index.entry(look.clone()).or_insert_with(|| {
            looks.push(look);
            looks.len() - 1
        });
        // Extend the run when the look carries on, or start a new one
        match runs.last_mut() {
            Some((_, until, last)) if *last == number => *until = frame + 1,
            _ => runs.push((frame, frame + 1, number)),
        }
    }
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let drawn: Vec<Result<(), AppError>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                let looks = &looks;
                scope.spawn(move || -> Result<(), AppError> {
                    // Draw every look this worker takes
                    for (number, look) in looks.iter().enumerate().skip(worker).step_by(threads) {
                        let layers = overlay::draw(look)?;
                        overlay::write_png(
                            &layers.paint,
                            &scratch.join(format!("paint{number}.png")),
                        )?;
                        overlay::write_mask(
                            &layers.mask,
                            &scratch.join(format!("mask{number}.png")),
                        )?;
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker.join().unwrap_or_else(|_| {
                    Err(AppError::Overlay(overlay::Error::Write(
                        "a drawing thread stopped".into(),
                    )))
                })
            })
            .collect()
    });
    drawn.into_iter().collect::<Result<(), AppError>>()?;
    let at = |frame: u32| Duration::from_secs(1) * frame / fps;
    let spans: Vec<(Duration, Duration)> = runs
        .iter()
        .map(|(from, until, _)| (at(*from), at(*until)))
        .collect();
    let list = |layer: &str| -> Result<PathBuf, AppError> {
        let names: Vec<String> = runs
            .iter()
            .map(|(_, _, n)| format!("{layer}{n}.png"))
            .collect();
        let path = scratch.join(format!("{layer}.ffconcat"));
        fs::write(
            &path,
            warp::overlay_list(&spans, &names, &format!("{layer}0.png")),
        )
        .map_err(|e| {
            AppError::Overlay(overlay::Error::Write(format!("{}: {e}", path.display())))
        })?;
        Ok(path)
    };
    Ok((list("paint")?, list("mask")?))
}

impl From<overlay::Error> for AppError {
    fn from(error: overlay::Error) -> Self {
        Self::Overlay(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{CAPTURE, CHAPTER};
    use std::fs;

    /// The arguments that record the tape into the temporary folder, with every other choice left at its default.
    fn args(tape: PathBuf) -> Args {
        Args {
            failshot: None,
            tape,
            out_dir: std::env::temp_dir(),
            recorder: platform::RecorderChoice::Auto,
        }
    }

    /// Writes a tape of the given content to a temporary file named for this run and the test.
    fn tape_file(name: &str, content: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("taperec-app-{}-{name}.yaml", std::process::id()));
        fs::write(&path, content).unwrap();
        path
    }

    // A tape that is missing meets a read error naming its path.
    #[test]
    fn missing_tape_is_a_read_error() {
        let path = PathBuf::from("/nonexistent/demo.yaml");

        let err = record(&args(path.clone())).unwrap_err();

        assert!(
            matches!(&err, AppError::Read { path: p, .. } if *p == path),
            "{err:?}"
        );
    }

    // An invalid tape meets a parse error that names its path, line and column.
    #[test]
    fn invalid_tape_is_a_parse_error_with_its_position() {
        let path = tape_file(
            "invalid",
            "version: 1\noutput: a.mp4\nsteps:\n  - jump: 3\n",
        );

        let err = record(&args(path.clone())).unwrap_err();

        assert!(
            matches!(
                &err,
                AppError::Parse {
                    error: tape::ParseError {
                        at: tape::Where::Position { line: 4, .. },
                        ..
                    },
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .starts_with(&format!("{}:4:", path.display())),
            "{err}"
        );
    }

    // The check reports each invalid tape and passes the valid ones.
    #[test]
    fn check_reports_each_invalid_tape() {
        let good = tape_file("good", "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 1s\n");
        let bad = tape_file("bad", "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 5x\n");

        let errors = check(&[good, bad.clone()]);

        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            matches!(&errors[0], AppError::Parse { path, .. } if *path == bad),
            "{errors:?}"
        );
    }

    // The timeline saves its marks as text alone.
    #[test]
    fn the_timeline_is_saved_without_drawing_anything() {
        let dir = std::env::temp_dir().join(format!("taperec-save-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let marks = warp::Marks {
            chapters: vec![warp::MarkedChapter {
                start: Duration::from_secs(1),
                end: Duration::from_secs(2),
                text: CHAPTER.into(),
            }],
            ..warp::Marks::default()
        };
        let path = dir.join("t.timeline.yaml");

        save_timeline(&path, CAPTURE, Pace::default(), marks).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(CHAPTER), "{text}");
        assert!(!text.contains(".png"), "{text}");
    }

    // Recording on an OS without an implementation names that OS.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn records_where_an_implementation_exists() {
        let path = tape_file(
            "elsewhere",
            "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 1s\n",
        );

        let recorded = record(&args(path));

        assert_eq!(
            recorded,
            Err(AppError::Desktop(desktop::Error::UnsupportedOs(
                std::env::consts::OS
            )))
        );
    }

    mod capture_stage {
        use std::collections::VecDeque;
        use std::time::Duration;

        use super::super::*;
        use crate::fixture::{BUTTON, CHAPTER, FAILSHOT, OUTPUT, RAW_CAPTURE, TYPED};
        use crate::platform::fake::{Capture, FakePlatform, FakeRecorder};
        use crate::platform::Window;

        /// A tape of the given steps, each a line of YAML.
        fn tape(items: &str) -> tape::Tape {
            tape::parse(&format!("version: 1\noutput: {OUTPUT}\nsteps:\n{items}")).unwrap()
        }

        /// Captures a tape of the given steps on a fresh fake desktop, returning its marks and the recorder.
        fn played(items: &str) -> (warp::Marks, FakeRecorder) {
            let platform = FakePlatform::default();
            let mut recorder = platform.recorder();
            let mut desktop = Desktop::new(platform);
            let marks = capture(
                &tape(items),
                &mut desktop,
                &mut recorder,
                Path::new(RAW_CAPTURE),
                None,
            )
            .unwrap();
            (marks, recorder)
        }

        /// A tape with a chapter, a zoom in, a sleep, a warp, a zoom out and a last sleep.
        fn warped_tape() -> String {
            format!("  - chapter: {CHAPTER}\n  - zoom: {{ point: {{ x: 400, y: 300 }}, scale: 2 }}\n  - sleep: 2s\n  - warp: {{ length: 5s, steps: [sleep: 10s] }}\n  - zoom: off\n  - sleep: 1s\n")
        }

        /// A tape that pastes, sleeps and presses a shortcut, with plain steps alone.
        fn plain_tape() -> String {
            format!("  - paste: {TYPED}\n  - sleep: 2s\n  - key: primary+k\n")
        }

        // The recording starts before the tape plays and stops after it.
        #[test]
        fn capture_starts_and_stops_around_the_tape() {
            let items = warped_tape();

            let (_, recorder) = played(&items);

            assert_eq!(
                recorder.events,
                [
                    Capture::Started(Path::new(RAW_CAPTURE).to_owned()),
                    Capture::Stopped
                ]
            );
        }

        // Warps fall on the capture clock between the start and the stop of the recording.
        #[test]
        fn marks_warps_on_the_capture_clock_between_start_and_stop() {
            let items = warped_tape();

            let (marks, _) = played(&items);

            let marked = &marks.warps;
            assert_eq!(marked.len(), 1);
            // Expect the warp to open after the 2 s sleep and close after its own 10 s
            assert_eq!(marked[0].start, Duration::from_secs(2));
            assert_eq!(marked[0].end, Duration::from_secs(12));
            assert_eq!(marked[0].length, Duration::from_secs(5));
        }

        // Zooms fall on the capture clock, each onto its point.
        #[test]
        fn marks_zooms_on_the_capture_clock_onto_their_points() {
            let items = warped_tape();

            let (marks, _) = played(&items);

            // Expect the zoom to start at once, onto its point, and end after the warp
            assert_eq!(
                marks.zooms,
                [
                    warp::MarkedZoom {
                        at: Duration::ZERO,
                        x: 400,
                        y: 300,
                        percent: 200,
                    },
                    warp::MarkedZoom {
                        at: Duration::from_secs(12),
                        x: 960,
                        y: 540,
                        percent: 100,
                    },
                ]
            );
        }

        // A chapter shows from its step until the capture ends.
        #[test]
        fn marks_a_chapter_until_the_capture_ends() {
            let items = warped_tape();

            let (marks, _) = played(&items);

            // Expect the text to show from the start until the capture ends after the last 1 s
            assert_eq!(
                marks.chapters,
                [warp::MarkedChapter {
                    start: Duration::ZERO,
                    end: Duration::from_secs(13),
                    text: CHAPTER.into(),
                }]
            );
        }

        // A failing step saves the failure screenshot and aborts the capture.
        #[test]
        fn a_failing_step_saves_the_failshot_and_aborts_capture() {
            let platform = FakePlatform::default();
            let mut recorder = platform.recorder();
            let mut desktop = Desktop::new(platform);

            let err = capture(
                &tape(&format!(
                    "  - click: {{ button: {BUTTON}, timeout: 1s }}\n  - sleep: 1s\n"
                )),
                &mut desktop,
                &mut recorder,
                Path::new(RAW_CAPTURE),
                Some(FAILSHOT),
            )
            .unwrap_err();

            assert_eq!(
                err,
                AppError::Desktop(desktop::Error::ControlNotFound(BUTTON.into()))
            );
            assert_eq!(recorder.events.last(), Some(&Capture::Aborted));
            assert!(desktop
                .into_platform()
                .calls
                .contains(&crate::platform::fake::Call::Screenshot(FAILSHOT.into())),);
        }

        // A recorder that dies interrupts the tape and aborts the capture.
        #[test]
        fn a_recorder_that_dies_interrupts_the_tape() {
            let platform = FakePlatform {
                shell: VecDeque::new(),
                ..FakePlatform::default()
            };
            let mut recorder = platform.recorder();
            recorder.dies_after = Some(3);
            let mut desktop = Desktop::new(platform);

            let err = capture(
                &tape("  - waitUntil: { command: never, timeout: 10m }\n"),
                &mut desktop,
                &mut recorder,
                Path::new(RAW_CAPTURE),
                None,
            )
            .unwrap_err();

            assert!(matches!(err, AppError::Record(_)), "{err:?}");
            assert_eq!(recorder.events.last(), Some(&Capture::Aborted));
        }

        // A plain tape marks its start and its end as its only moments.
        #[test]
        fn a_plain_tape_marks_its_start_and_end() {
            let items = plain_tape();

            let (marked, _) = played(&items);

            let names: Vec<&str> = marked.moments.iter().map(|m| m.name.as_str()).collect();
            assert_eq!(names, ["start", "end"]);
        }

        // A plain tape marks each shortcut at its step's start, labelled by the platform.
        #[test]
        fn a_plain_tape_marks_its_shortcuts_at_their_steps() {
            let items = plain_tape();

            let (marked, _) = played(&items);

            let keys: Vec<(Duration, Vec<String>)> = marked
                .keys
                .iter()
                .map(|k| (k.at, k.labels.clone()))
                .collect();
            assert_eq!(
                keys,
                [
                    (Duration::ZERO, vec!["paste".to_owned()]),
                    (
                        Duration::from_secs(2),
                        vec!["primary".to_owned(), "k".to_owned()]
                    ),
                ]
            );
        }

        // A plain tape marks the sleep between its steps, which the tape shows at its own pace.
        #[test]
        fn a_plain_tape_marks_its_sleeps() {
            let items = plain_tape();

            let (marked, _) = played(&items);

            assert_eq!(
                marked.sleeps,
                [warp::Stretch {
                    start: Duration::ZERO,
                    end: Duration::from_secs(2),
                }]
            );
        }

        // A plain tape leaves every after effect empty.
        #[test]
        fn a_plain_tape_leaves_the_after_effects_empty() {
            let items = plain_tape();

            let (marked, _) = played(&items);

            assert_eq!(
                warp::Marks {
                    moments: Vec::new(),
                    keys: Vec::new(),
                    sleeps: Vec::new(),
                    ..marked
                },
                warp::Marks::default()
            );
        }

        // A plain tape stops the capture once it ends.
        #[test]
        fn a_plain_tape_stops_the_capture_at_its_end() {
            let items = plain_tape();

            let (_, recorder) = played(&items);

            assert_eq!(recorder.events.last(), Some(&Capture::Stopped));
        }

        // Marks fall on the capture clock with the position and the window they name.
        #[test]
        fn marks_fall_on_the_capture_clock_with_the_position_and_window_found() {
            let window = tape::Rect {
                x: 100,
                y: 120,
                width: 800,
                height: 600,
            };
            let platform = FakePlatform {
                window: Some(Window {
                    app: "Files".into(),
                    frame: window,
                }),
                ..FakePlatform::default()
            };
            let mut recorder = platform.recorder();
            let mut desktop = Desktop::new(platform);

            let marks = capture(
                &tape("  - sleep: 2s\n  - mark: typed\n  - sleep: 1s\n  - mark: { name: results, at: { point: { x: 400, y: 300 } } }\n  - sleep: 1s\n"),
                &mut desktop,
                &mut recorder,
                Path::new(RAW_CAPTURE),
                None,
            )
            .unwrap();

            let moment = |name: &str, at, position, window| warp::Moment {
                name: name.into(),
                at: Duration::from_secs(at),
                position,
                window,
            };
            assert_eq!(
                marks.moments,
                [
                    moment("start", 0, None, None),
                    moment("typed", 2, None, None),
                    moment(
                        "results",
                        3,
                        Some(tape::Point { x: 400, y: 300 }),
                        Some(window)
                    ),
                    moment("end", 4, None, None),
                ]
            );
        }
    }
}
