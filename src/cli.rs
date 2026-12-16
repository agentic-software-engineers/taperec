//! Command-line arguments.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

pub use crate::platform::RecorderChoice;

/// Usage text shown for `--help` and after argument errors.
pub const USAGE: &str =
    "usage: taperec <tape.yaml> [--out-dir DIR] [--failshot PNG] [--recorder auto|native|ffmpeg]
       taperec check <tape.yaml>...
       taperec launchers
       taperec render <name.timeline.yaml> [--edit FILE] [--out FILE]
       taperec schema [tape|edit]";

/// Parsed arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// The tape to play.
    pub tape: PathBuf,
    /// Where the recording is written, by default the current directory.
    pub out_dir: PathBuf,
    /// Where to save a screenshot of the desktop if a step fails.
    pub failshot: Option<String>,
    /// How to capture the screen.
    pub recorder: RecorderChoice,
}

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// Record a tape.
    Record(Args),
    /// Validate tapes only.
    Check(Vec<PathBuf>),
    /// List the app launchers on screen, the names `launcher:` targets take.
    Launchers,
    /// Print the JSON Schema of tapes or edit files.
    Schema(SchemaKind),
    /// Build a video from a recording's timeline file.
    Render {
        /// The timeline file.
        timeline: PathBuf,
        /// The edit file applied on top.
        edit: Option<PathBuf>,
        /// The video to write.
        out: PathBuf,
    },
    /// Print usage.
    Help,
    /// Print the version.
    Version,
}

/// Which file's JSON Schema to print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaKind {
    /// A tape.
    Tape,
    /// An edit file.
    Edit,
}

/// Why the arguments were rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageError {
    /// A missing tape.
    MissingTape,
    /// A missing timeline file.
    MissingTimeline,
    /// A second tape.
    ExtraArgument(OsString),
    /// An unknown option.
    UnknownOption(OsString),
    /// An option whose value must be UTF-8 text.
    NotUtf8(&'static str),
    /// An option missing its value.
    MissingValue(&'static str),
    /// A `--recorder` other than `auto`, `native` or `ffmpeg`.
    UnknownRecorder(OsString),
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Name the problem in the user's terms
        match self {
            Self::MissingTape => write!(f, "no tape given"),
            Self::MissingTimeline => write!(f, "no timeline given"),
            Self::ExtraArgument(arg) => write!(f, "unexpected argument {}", arg.to_string_lossy()),
            Self::UnknownOption(arg) => write!(f, "unknown option {}", arg.to_string_lossy()),
            Self::NotUtf8(option) => write!(f, "{option} needs a UTF-8 path"),
            Self::MissingValue(option) => write!(f, "{option} needs a value"),
            Self::UnknownRecorder(name) => write!(
                f,
                "--recorder takes auto, native or ffmpeg, not {}",
                name.to_string_lossy()
            ),
        }
    }
}

impl std::error::Error for UsageError {}

/// Parses arguments after the program name.
///
/// # Errors
///
/// A [`UsageError`] for anything beyond one tape, `--out-dir DIR` and `--failshot PNG`.
pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> Result<Invocation, UsageError> {
    let mut args = args.into_iter().peekable();
    // Hand a subcommand its own arguments, and read the rest as a recording
    match args.peek().and_then(|arg| arg.to_str()) {
        Some("check") => {
            args.next();
            let tapes: Vec<PathBuf> = args.map(PathBuf::from).collect();
            // Ask for at least one tape
            return if tapes.is_empty() {
                Err(UsageError::MissingTape)
            } else {
                // Check every tape given
                Ok(Invocation::Check(tapes))
            };
        }
        Some("launchers") => {
            args.next();
            // Take no arguments
            return match args.next() {
                Some(extra) => Err(UsageError::ExtraArgument(extra)),
                None => Ok(Invocation::Launchers),
            };
        }
        Some("render") => {
            args.next();
            return render(args);
        }
        Some("schema") => {
            args.next();
            // Default to the tape schema
            let kind = match args.next() {
                None => SchemaKind::Tape,
                // Take a known file kind by name
                Some(kind) => match kind.to_str() {
                    Some("tape") => SchemaKind::Tape,
                    Some("edit") => SchemaKind::Edit,
                    _ => return Err(UsageError::ExtraArgument(kind)),
                },
            };
            // Take one schema kind at most
            return match args.next() {
                Some(extra) => Err(UsageError::ExtraArgument(extra)),
                None => Ok(Invocation::Schema(kind)),
            };
        }
        _ => {}
    }
    let mut tape = None;
    let mut out_dir = None;
    let mut failshot = None;
    let mut recorder = RecorderChoice::Auto;
    // Read options and the tape in any order
    while let Some(arg) = args.next() {
        // Sort the argument into an option, its value or the tape
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Invocation::Help),
            Some("-V" | "--version") => return Ok(Invocation::Version),
            Some("--failshot") => {
                let value = args.next().ok_or(UsageError::MissingValue("--failshot"))?;
                failshot = Some(
                    value
                        .into_string()
                        .map_err(|_| UsageError::NotUtf8("--failshot"))?,
                );
            }
            Some("--out-dir") => {
                out_dir = Some(args.next().ok_or(UsageError::MissingValue("--out-dir"))?);
            }
            Some("--recorder") => {
                let value = args.next().ok_or(UsageError::MissingValue("--recorder"))?;
                // Take a known recorder by name
                recorder = match value.to_str() {
                    Some("auto") => RecorderChoice::Auto,
                    Some("ffmpeg") => RecorderChoice::Ffmpeg,
                    Some("native") => RecorderChoice::Native,
                    _ => return Err(UsageError::UnknownRecorder(value)),
                };
            }
            Some(option) if option.starts_with('-') => return Err(UsageError::UnknownOption(arg)),
            _ if tape.is_some() => return Err(UsageError::ExtraArgument(arg)),
            _ => tape = Some(arg),
        }
    }
    Ok(Invocation::Record(Args {
        tape: tape.ok_or(UsageError::MissingTape)?.into(),
        out_dir: out_dir.unwrap_or_else(|| ".".into()).into(),
        failshot,
        recorder,
    }))
}

/// Parses `render <timeline> [--edit FILE] [--out FILE]`. By default the video sits next to the timeline.
fn render(args: impl Iterator<Item = OsString>) -> Result<Invocation, UsageError> {
    let mut args = args;
    let mut timeline: Option<PathBuf> = None;
    let mut edit = None;
    let mut out = None;
    // Read options and the timeline in any order
    while let Some(arg) = args.next() {
        // Sort the argument into an option, its value or the timeline
        match arg.to_str() {
            Some("--edit") => {
                edit = Some(
                    args.next()
                        .ok_or(UsageError::MissingValue("--edit"))?
                        .into(),
                );
            }
            Some("--out") => {
                out = Some(args.next().ok_or(UsageError::MissingValue("--out"))?.into());
            }
            Some(option) if option.starts_with('-') => return Err(UsageError::UnknownOption(arg)),
            _ if timeline.is_some() => return Err(UsageError::ExtraArgument(arg)),
            _ => timeline = Some(arg.into()),
        }
    }
    let timeline = timeline.ok_or(UsageError::MissingTimeline)?;
    // Take the video path the user gave
    let out = if let Some(out) = out {
        out
    } else {
        // Place the video next to the timeline under the timeline's name
        let name = timeline
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let stem = name
            .strip_suffix(".timeline.yaml")
            .ok_or(UsageError::MissingValue("--out"))?;
        timeline.with_file_name(format!("{stem}.mp4"))
    };
    Ok(Invocation::Render {
        timeline,
        edit,
        out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{EDIT_FILE, FAILSHOT, OUTPUT, OUT_DIR, TAPE_FILE, TIMELINE};

    /// Parses arguments given as plain strings.
    fn parse_strs(args: &[&str]) -> Result<Invocation, UsageError> {
        parse(args.iter().map(OsString::from))
    }

    /// A recording of the tape into the folder, with every other choice left at its default.
    fn record(tape: &str, out_dir: &str) -> Invocation {
        Invocation::Record(Args {
            tape: tape.into(),
            out_dir: out_dir.into(),
            failshot: None,
            recorder: RecorderChoice::Auto,
        })
    }

    // The recorder is chosen automatically unless the invocation names a known one.
    #[test]
    fn recorder_is_auto_unless_chosen() {
        // Take the recorder a parse with the name chooses, or the whole outcome when it records nothing
        let chosen = |name: &str| match parse_strs(&[TAPE_FILE, "--recorder", name]) {
            Ok(Invocation::Record(args)) => Ok(args.recorder),
            other => Err(other),
        };
        assert_eq!(chosen("ffmpeg"), Ok(RecorderChoice::Ffmpeg));
        assert_eq!(chosen("native"), Ok(RecorderChoice::Native));
        assert_eq!(chosen("auto"), Ok(RecorderChoice::Auto));
        assert_eq!(
            parse_strs(&[TAPE_FILE, "--recorder", "obs"]),
            Err(UsageError::UnknownRecorder("obs".into()))
        );
        assert_eq!(
            parse_strs(&[TAPE_FILE, "--recorder"]),
            Err(UsageError::MissingValue("--recorder"))
        );
    }

    // The failure screenshot option takes the path that follows it.
    #[test]
    fn failshot_takes_a_path() {
        assert_eq!(
            parse_strs(&[TAPE_FILE, "--failshot", FAILSHOT]),
            Ok(Invocation::Record(Args {
                tape: TAPE_FILE.into(),
                out_dir: ".".into(),
                failshot: Some(FAILSHOT.into()),
                recorder: RecorderChoice::Auto,
            }))
        );
        assert_eq!(
            parse_strs(&[TAPE_FILE, "--failshot"]),
            Err(UsageError::MissingValue("--failshot"))
        );
    }

    // The failure screenshot option takes a path in UTF-8 alone.
    #[test]
    fn failshot_needs_a_utf8_path() {
        use std::os::unix::ffi::OsStringExt;
        let args = [
            OsString::from(TAPE_FILE),
            OsString::from("--failshot"),
            OsString::from_vec(b"/out/\xff.png".to_vec()),
        ];
        assert_eq!(parse(args), Err(UsageError::NotUtf8("--failshot")));
    }

    // A tape alone records into the current folder.
    #[test]
    fn tape_alone_records_into_current_directory() {
        assert_eq!(parse_strs(&[TAPE_FILE]), Ok(record(TAPE_FILE, ".")));
    }

    // The output folder option applies on either side of the tape.
    #[test]
    fn out_dir_before_or_after_tape() {
        assert_eq!(
            parse_strs(&[TAPE_FILE, "--out-dir", OUT_DIR]),
            Ok(record(TAPE_FILE, OUT_DIR))
        );
        assert_eq!(
            parse_strs(&["--out-dir", OUT_DIR, TAPE_FILE]),
            Ok(record(TAPE_FILE, OUT_DIR))
        );
    }

    // The version option shows the version whatever else the invocation holds.
    #[test]
    fn version_wins() {
        assert_eq!(parse_strs(&["--version"]), Ok(Invocation::Version));
        assert_eq!(parse_strs(&[TAPE_FILE, "-V"]), Ok(Invocation::Version));
    }

    // The help option shows the help whatever else the invocation holds.
    #[test]
    fn help_wins() {
        assert_eq!(parse_strs(&["--help"]), Ok(Invocation::Help));
        assert_eq!(parse_strs(&[TAPE_FILE, "-h"]), Ok(Invocation::Help));
    }

    // The check command takes one or more tapes.
    #[test]
    fn check_takes_one_or_more_tapes() {
        assert_eq!(
            parse_strs(&["check", "a.yaml", "b.yaml"]),
            Ok(Invocation::Check(vec!["a.yaml".into(), "b.yaml".into()]))
        );
        assert_eq!(parse_strs(&["check"]), Err(UsageError::MissingTape));
    }

    // A render writes its video next to the timeline unless the invocation names another path.
    #[test]
    fn render_writes_next_to_the_timeline_unless_told() {
        assert_eq!(
            parse_strs(&["render", "out/smoke.timeline.yaml"]),
            Ok(Invocation::Render {
                timeline: "out/smoke.timeline.yaml".into(),
                edit: None,
                out: "out/smoke.mp4".into(),
            })
        );
        assert_eq!(
            parse_strs(&["render", TIMELINE, "--out", OUTPUT, "--edit", EDIT_FILE]),
            Ok(Invocation::Render {
                timeline: TIMELINE.into(),
                edit: Some(EDIT_FILE.into()),
                out: OUTPUT.into(),
            })
        );
        assert_eq!(
            parse_strs(&["render", "t.yaml"]),
            Err(UsageError::MissingValue("--out"))
        );
        assert_eq!(parse_strs(&["render"]), Err(UsageError::MissingTimeline));
        assert_eq!(
            parse_strs(&["render", "t.timeline.yaml", "--edit"]),
            Err(UsageError::MissingValue("--edit"))
        );
    }

    // Listing the launchers takes no arguments.
    #[test]
    fn launchers_take_no_arguments() {
        assert_eq!(parse_strs(&["launchers"]), Ok(Invocation::Launchers));
        assert_eq!(
            parse_strs(&["launchers", "x"]),
            Err(UsageError::ExtraArgument("x".into()))
        );
    }

    // The schema command shows the tape schema unless the invocation names the edit schema.
    #[test]
    fn schema_is_the_tapes_unless_told() {
        assert_eq!(
            parse_strs(&["schema"]),
            Ok(Invocation::Schema(SchemaKind::Tape))
        );
        assert_eq!(
            parse_strs(&["schema", "edit"]),
            Ok(Invocation::Schema(SchemaKind::Edit))
        );
        assert_eq!(
            parse_strs(&["schema", "x"]),
            Err(UsageError::ExtraArgument("x".into()))
        );
        assert_eq!(
            parse_strs(&["schema", "tape", "x"]),
            Err(UsageError::ExtraArgument("x".into()))
        );
    }

    // Missing, extra and unknown arguments each meet their own usage error.
    #[test]
    fn rejects_bad_arguments() {
        assert_eq!(parse_strs(&[]), Err(UsageError::MissingTape));
        assert_eq!(
            parse_strs(&["a.yaml", "b.yaml"]),
            Err(UsageError::ExtraArgument("b.yaml".into()))
        );
        assert_eq!(
            parse_strs(&["--fast", "a.yaml"]),
            Err(UsageError::UnknownOption("--fast".into()))
        );
        assert_eq!(
            parse_strs(&["a.yaml", "--out-dir"]),
            Err(UsageError::MissingValue("--out-dir"))
        );
    }
}
