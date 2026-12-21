//! The recorder process, and video encoding with ffmpeg.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::num::NonZeroU32;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::still;
use crate::units::{self, Finer};
use crate::warp::Stretch;

/// ffmpeg options that keep output to errors and overwrite the target.
pub(crate) const QUIET: [&str; 4] = ["-hide_banner", "-loglevel", "error", "-y"];

/// ffmpeg options for H.264 that plays everywhere.
pub(crate) const H264: [&str; 8] = [
    "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
];

/// ffmpeg options for an MP4 that streams from its first byte.
pub(crate) const MP4: [&str; 2] = ["-movflags", "+faststart"];

/// The metadata tag holding the clock time of a capture's first frame, in seconds.
pub const START_TAG: &str = "com.taperec.start";

/// How often a starting recorder's output file is checked.
const FILE_POLL: Duration = Duration::from_millis(50);
/// How long the recorder gets to exit after `q` before it is ended.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Recording frame rate.
pub const FPS: NonZeroU32 = NonZeroU32::MIN.saturating_add(29);

/// ffmpeg arguments that record the OS's screen `input` into a Matroska `out`. The OS names its own screen
/// input, with its format, frame rate and source, and the encoding is the same everywhere.
///
/// Frames carry wall-clock times, the clock the timeline marks warps on.
#[must_use]
pub fn ffmpeg_args(input: &[OsString], out: &Path) -> Vec<OsString> {
    #[rustfmt::skip]
    let clock = [
        // Shorten the stats period, the beat at which ffmpeg reads `q`
        "-stats_period", "0.05",
        "-use_wallclock_as_timestamps", "1",
    ];
    // Matroska keeps the wall-clock times whole. Written live, one-second clusters reach the disk
    // as they close, so a killed recorder loses under a second.
    #[rustfmt::skip]
    let stream = [
        "-tune", "zerolatency", "-copyts", "-flush_packets", "1",
        "-f", "matroska", "-live", "1", "-cluster_time_limit", "1000",
    ];
    QUIET
        .into_iter()
        .chain(clock)
        .map(OsString::from)
        .chain(input.iter().cloned())
        .chain(H264.into_iter().chain(stream).map(OsString::from))
        .chain([out.as_os_str().to_owned()])
        .collect()
}

/// ffmpeg arguments that copy a capture into an MP4 starting at time zero.
#[must_use]
pub fn remux_args(capture: &Path, out: &Path) -> Vec<OsString> {
    let copy = ["-c", "copy", "-avoid_negative_ts", "make_zero"];
    QUIET
        .map(OsString::from)
        .into_iter()
        .chain([OsString::from("-i"), capture.as_os_str().to_owned()])
        .chain(copy.map(OsString::from))
        .chain(MP4.map(OsString::from))
        .chain([out.as_os_str().to_owned()])
        .collect()
}

/// Runs `program args…` to produce `out`, removing a partial `out` on failure.
///
/// # Errors
///
/// [`Error::Spawn`] for a failed start, [`Error::Exit`] for a failing exit status.
pub fn encode(program: &str, args: &[OsString], out: &Path) -> Result<(), Error> {
    run(program, args).map(drop).inspect_err(|_| {
        // Remove the partial file on a best-effort basis
        let _ = fs::remove_file(out);
    })
}

/// When the video at `path` starts: the clock time of its first frame, from its [`START_TAG`] or else
/// the container's start time.
///
/// # Errors
///
/// [`Error::Spawn`]/[`Error::Exit`] for a failing prober, [`Error::Probe`] for unexpected output.
pub fn probe_start(program: &str, path: &Path) -> Result<Duration, Error> {
    let entries = format!("format=start_time:format_tags={START_TAG}");
    let args = [
        "-v",
        "error",
        "-show_entries",
        &entries,
        "-of",
        "default=noprint_wrappers=1",
    ]
    .map(OsString::from)
    .into_iter()
    .chain([path.as_os_str().to_owned()])
    .collect::<Vec<_>>();
    let output = run(program, &args)?;
    let text = String::from_utf8_lossy(&output.stdout);
    parse_start(&text).ok_or_else(|| Error::Probe(text.into_owned()))
}

/// The still stretches of the video at `path`, each unchanged for `after` or more, on its clock from its first
/// frame: ffmpeg's `freezedetect` over a small copy, with a noise floor that keeps a blinking caret still. A
/// stretch still at the video's end runs to `end`.
///
/// # Errors
///
/// [`Error::Spawn`]/[`Error::Exit`] for a failing ffmpeg.
pub fn probe_stills(
    program: &str,
    path: &Path,
    after: Duration,
    end: Duration,
) -> Result<Vec<Stretch>, Error> {
    let filter = format!(
        "scale=480:-2,freezedetect=n=-50dB:d={},metadata=mode=print:file=-",
        after.as_secs_f64()
    );
    let args = ["-v", "error", "-i"]
        .map(OsString::from)
        .into_iter()
        .chain([path.as_os_str().to_owned()])
        .chain(["-an", "-vf", &filter, "-f", "null", "-"].map(OsString::from))
        .collect::<Vec<_>>();
    let output = run(program, &args)?;
    Ok(still::parse(&String::from_utf8_lossy(&output.stdout), end))
}

/// The start in ffprobe's `key=value` lines: the tag `ScreenCaptureKit` captures carry, else `start_time`,
/// which ffmpeg's captures set to the wall clock.
fn parse_start(text: &str) -> Option<Duration> {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .and_then(|v| units::seconds(v.trim(), Finer::Truncate))
    };
    value(&format!("TAG:{START_TAG}")).or_else(|| value("start_time"))
}

/// Runs `program args…` to completion with empty stdin, requiring success.
#[expect(
    clippy::disallowed_methods,
    reason = "the recorder module is the seam that runs ffmpeg and its helpers"
)]
fn run(program: &str, args: &[OsString]) -> Result<Output, Error> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::spawn(program, &e))?;
    // Hand back the output of a clean exit
    if output.status.success() {
        Ok(output)
    } else {
        // Report the first lines, which name the cause such as a filter ffmpeg rejected
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(6)
            .collect();
        Err(Error::Exit {
            program: program.to_owned(),
            code: output.status.code(),
            detail: lines.join(" | "),
        })
    }
}

/// Why recording or encoding failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A program that failed to start.
    Spawn {
        /// The program.
        program: String,
        /// The I/O error.
        detail: String,
    },
    /// A failed attempt to stop the recorder.
    Stop {
        /// The program.
        program: String,
        /// The I/O error.
        detail: String,
    },
    /// A recorder that missed its deadline to report it was recording.
    NotReady {
        /// The program.
        program: String,
        /// How long it had.
        limit: Duration,
    },
    /// A program that exited with a failure.
    Exit {
        /// The program.
        program: String,
        /// Its exit code, or `None` if a signal ended it.
        code: Option<i32>,
        /// The end of what it wrote to stderr, where it was kept.
        detail: String,
    },
    /// The OS's own capture failing, with its reason.
    Capture(String),
    /// Prober output in an unexpected shape.
    Probe(String),
}

impl Error {
    fn spawn(program: &str, error: &std::io::Error) -> Self {
        Self::Spawn {
            program: program.to_owned(),
            detail: error.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Name the program and what went wrong with it
        match self {
            Self::Spawn { program, detail } => write!(f, "could not start {program}: {detail}"),
            Self::Stop { program, detail } => write!(f, "could not stop {program}: {detail}"),
            Self::NotReady { program, limit } => {
                write!(f, "{program} did not start recording within {limit:?}")
            }
            Self::Exit {
                program,
                code: Some(code),
                detail,
            } if detail.is_empty() => write!(f, "{program} exited with {code}"),
            Self::Exit {
                program,
                code: Some(code),
                detail,
            } => write!(f, "{program} exited with {code}: {detail}"),
            Self::Exit {
                program,
                code: None,
                ..
            } => write!(f, "{program} was killed"),
            Self::Capture(reason) => write!(f, "screen capture failed: {reason}"),
            Self::Probe(output) => {
                write!(
                    f,
                    "expected a {START_TAG} time from ffprobe, got {output:?}"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// A running recorder that is killed when dropped before [`Recording::stop`].
#[derive(Debug)]
pub struct Recording {
    program: String,
    child: Option<Child>,
    /// The recorder's stdout, line by line.
    lines: Receiver<String>,
}

impl Recording {
    /// Starts `program args…` with stdin piped and its stdout lines read.
    ///
    /// # Errors
    ///
    /// [`Error::Spawn`] for a failed start.
    #[expect(
        clippy::disallowed_methods,
        reason = "the recorder module is the seam that runs the recorder"
    )]
    pub fn start(program: &str, args: &[OsString]) -> Result<Self, Error> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| Error::spawn(program, &e))?;
        let (send, lines) = mpsc::channel();
        // Read the recorder's stdout on a thread of its own
        if let Some(stdout) = child.stdout.take() {
            thread::spawn(move || {
                // Pass each line on as it arrives
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    // Let a send fail once the waiting has ended
                    let _ = send.send(line);
                }
            });
        }
        Ok(Self {
            program: program.to_owned(),
            child: Some(child),
            lines,
        })
    }

    /// Waits up to `limit` for the recorder to put data in `out`, its sign that frames are being written.
    ///
    /// # Errors
    ///
    /// [`Error::Exit`] if the recorder exits first, [`Error::NotReady`] past `limit`.
    #[expect(
        clippy::disallowed_methods,
        reason = "a starting recorder is a real process on the real clock"
    )]
    pub fn wait_for_file(&mut self, out: &Path, limit: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + limit;
        // Check the file until it has data, the recorder exits or time runs out
        loop {
            // Finish once the file holds data
            if fs::metadata(out).is_ok_and(|m| m.len() > 0) {
                return Ok(());
            }
            self.check()?;
            // Give up once the deadline passes
            if Instant::now() >= deadline {
                return Err(Error::NotReady {
                    program: self.program.clone(),
                    limit,
                });
            }
            thread::sleep(FILE_POLL);
        }
    }

    /// Waits up to `limit` for the recorder to print `line`, its sign that frames are being written.
    ///
    /// # Errors
    ///
    /// [`Error::Exit`] if the recorder exits first, [`Error::NotReady`] past `limit`.
    pub fn wait_for(&mut self, line: &str, limit: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + limit;
        // Read lines until the expected one shows, the recorder exits or time runs out
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            // Finish on the expected line and pass over any other
            match self.lines.recv_timeout(left) {
                Ok(printed) if printed == line => return Ok(()),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(Error::NotReady {
                        program: self.program.clone(),
                        limit,
                    });
                }
                Err(RecvTimeoutError::Disconnected) => {
                    // Reap the recorder for its status, since stdout closes as it exits
                    let status = self.child.as_mut().map(Child::wait);
                    return Err(Error::Exit {
                        program: self.program.clone(),
                        code: status.and_then(Result::ok).and_then(|s| s.code()),
                        detail: String::new(),
                    });
                }
            }
        }
    }

    /// Sends the quit key `q`, closes stdin and ends the recorder after a grace period.
    ///
    /// # Errors
    ///
    /// [`Error::Stop`] for a failed `q`, [`Error::Exit`] for a failing exit status.
    pub fn stop(self) -> Result<(), Error> {
        self.stop_within(STOP_GRACE)
    }

    /// Stops like [`Recording::stop`] with `grace` as the time to exit.
    ///
    /// # Errors
    ///
    /// As [`Recording::stop`].
    pub fn stop_within(mut self, grace: Duration) -> Result<(), Error> {
        // Stop a running recorder once
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        // Close stdin after `q` so a reader blocked on it ends too
        let sent = child
            .stdin
            .take()
            .ok_or_else(|| "stdin is not piped".to_owned())
            .and_then(|mut stdin| stdin.write_all(b"q").map_err(|e| e.to_string()));
        let waited = crate::process::wait_within(&mut child, grace)
            .map_err(|e| self.stop_error(e.to_string()))?;
        // End a recorder that lingers past the grace, as it has written what it can
        let Some(status) = waited else {
            let _ = child.kill();
            let _ = child.wait();
            return sent.map_err(|detail| self.stop_error(detail));
        };
        sent.map_err(|detail| self.stop_error(detail))?;
        // Accept a clean exit
        if status.success() {
            Ok(())
        } else {
            // Report a failing exit
            Err(Error::Exit {
                program: self.program.clone(),
                code: status.code(),
                detail: String::new(),
            })
        }
    }

    /// Confirms the recorder is still running.
    ///
    /// # Errors
    ///
    /// [`Error::Exit`] with the recorder's exit code once it has exited.
    pub fn check(&mut self) -> Result<(), Error> {
        // Ask a running recorder whether it has exited
        let status = match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(status)) => status,
            Some(Err(e)) => return Err(self.stop_error(e.to_string())),
            None => return Ok(()),
        };
        // Report an exit as a failure
        match status {
            None => Ok(()),
            Some(status) => Err(Error::Exit {
                program: self.program.clone(),
                code: status.code(),
                detail: String::new(),
            }),
        }
    }

    /// Kills the recorder, leaving its partial file to inspect.
    pub fn abort(mut self) {
        self.kill();
    }

    fn stop_error(&self, detail: String) -> Error {
        Error::Stop {
            program: self.program.clone(),
            detail,
        }
    }

    fn kill(&mut self) {
        // Kill and reap the child, running or exited
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Arguments as plain strings for comparison.
    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// A fresh path inside a test directory of its own, named after `name`.
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("taperec-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("out")
    }

    /// Arguments that make `sh` run `script`.
    fn sh(script: &str) -> [OsString; 2] {
        ["-c".into(), script.into()]
    }

    /// The error of `sh` exiting with `code` and no detail.
    fn exit(code: i32) -> Error {
        Error::Exit {
            program: "sh".into(),
            code: Some(code),
            detail: String::new(),
        }
    }

    /// A stand-in recorder that stores the first byte it reads into `path`.
    fn fake_ffmpeg(path: &Path) -> Recording {
        let script = format!("head -c1 > '{}'", path.display());
        Recording::start("sh", &sh(&script)).unwrap()
    }

    // A screen input records as H.264 with wall-clock timestamps into a live Matroska file.
    #[test]
    fn records_a_screen_input_as_h264_on_the_wall_clock() {
        #[rustfmt::skip]
        let expected = [
            "-hide_banner", "-loglevel", "error", "-y",
            "-stats_period", "0.05",
            "-use_wallclock_as_timestamps", "1",
            "-f", "screen-format", "-i", "screen",
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
            "-tune", "zerolatency", "-copyts", "-flush_packets", "1",
            "-f", "matroska", "-live", "1", "-cluster_time_limit", "1000",
            "/out/demo.raw.mkv",
        ];
        let input: Vec<OsString> = ["-f", "screen-format", "-i", "screen"]
            .into_iter()
            .map(OsString::from)
            .collect();

        let args = ffmpeg_args(&input, Path::new("/out/demo.raw.mkv"));

        assert_eq!(strings(&args), expected);
    }

    // A remux copies the streams into an MP4 that starts at zero.
    #[test]
    fn remuxes_into_mp4_starting_at_zero() {
        #[rustfmt::skip]
        let expected = [
            "-hide_banner", "-loglevel", "error", "-y",
            "-i", "/out/demo.ts", "-c", "copy", "-avoid_negative_ts", "make_zero",
            "-movflags", "+faststart",
            "/out/demo.mp4",
        ];

        let args = remux_args(Path::new("/out/demo.ts"), Path::new("/out/demo.mp4"));

        assert_eq!(strings(&args), expected);
    }

    // Stopping sends `q` to the recorder and waits for it to exit.
    #[test]
    fn stop_sends_q_and_waits() {
        let path = temp("stop");

        let stopped = fake_ffmpeg(&path).stop();

        assert_eq!(stopped, Ok(()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "q");
    }

    // Stopping ends a recorder that lingers after `q` within the grace period.
    #[test]
    fn stop_ends_a_recorder_that_lingers_after_q() {
        let recording = Recording::start("sh", &sh("exec sleep 30")).unwrap();
        let started = std::time::Instant::now();

        let stopped = recording.stop_within(Duration::from_millis(200));

        assert_eq!(stopped, Ok(()));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    // Stopping reports the exit code of a recorder that fails.
    #[test]
    fn stop_reports_failed_exit() {
        let recording = Recording::start("sh", &sh("head -c1 >/dev/null; exit 3")).unwrap();

        let stopped = recording.stop();

        assert_eq!(stopped, Err(exit(3)));
    }

    // Aborting kills the recorder and keeps the file it wrote so far.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "lets a real child process write before it is killed"
    )]
    fn abort_kills_and_keeps_the_partial_file() {
        let path = temp("abort");
        let script = format!("echo partial > '{}'; sleep 30", path.display());
        let recording = Recording::start("sh", &sh(&script)).unwrap();
        std::thread::sleep(Duration::from_millis(200));

        recording.abort();

        assert_eq!(fs::read_to_string(&path).unwrap(), "partial\n");
    }

    // A check passes while the recorder runs.
    #[test]
    fn check_passes_while_running() {
        let mut recording = fake_ffmpeg(&temp("running"));

        let checked = recording.check();

        assert_eq!(checked, Ok(()));
        recording.stop().unwrap();
    }

    // A check reports the exit code of a recorder that ended early.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "waits for a real child process to exit"
    )]
    fn check_reports_early_exit() {
        let mut recording = Recording::start("sh", &sh("exit 4")).unwrap();
        std::thread::sleep(Duration::from_millis(200));

        let checked = recording.check();

        assert_eq!(checked, Err(exit(4)));
    }

    // An encode leaves the output the program wrote.
    #[test]
    fn encode_writes_output() {
        let out = temp("encode-ok");
        let script = format!("echo video > '{}'", out.display());

        let encoded = encode("sh", &sh(&script), &out);

        assert_eq!(encoded, Ok(()));
        assert_eq!(fs::read_to_string(&out).unwrap(), "video\n");
    }

    // A failed encode removes its partial output.
    #[test]
    fn encode_removes_partial_output_on_failure() {
        let out = temp("encode-fail");
        let script = format!("echo partial > '{}'; exit 3", out.display());

        let encoded = encode("sh", &sh(&script), &out);

        assert_eq!(encoded, Err(exit(3)));
        assert!(!out.exists());
    }

    // An error names the program that failed.
    #[test]
    fn errors_name_the_program_that_failed() {
        let out = temp("named");

        let err = encode("/nonexistent/taperec-caption", &[], &out).unwrap_err();

        assert!(
            err.to_string().contains("/nonexistent/taperec-caption"),
            "{err}"
        );
    }

    // An encode with a missing program reports a spawn error.
    #[test]
    fn encode_reports_missing_program() {
        let out = temp("encode-spawn");

        let err = encode("/nonexistent/ffmpeg", &[], &out).unwrap_err();

        assert!(matches!(err, Error::Spawn { .. }), "{err:?}");
    }

    // The start tag wins over the container start.
    #[test]
    fn the_start_tag_wins_over_the_container_start() {
        let text = "start_time=0.000000\nTAG:com.taperec.start=1792327838.634795\n";

        let start = parse_start(text);

        assert_eq!(start, Some(Duration::from_micros(1_792_327_838_634_795)));
    }

    // The container start serves as the fallback when the start tag is absent.
    #[test]
    fn the_container_start_serves_as_the_fallback() {
        let text = "start_time=1792327838.500000\n";

        let start = parse_start(text);

        assert_eq!(start, Some(Duration::from_millis(1_792_327_838_500)));
    }

    // Probe output that holds no time parses as an absent start.
    #[test]
    fn output_that_holds_no_time_parses_as_an_absent_start() {
        // Parse each output that lacks a time
        for text in ["start_time=N/A\n", ""] {
            let start = parse_start(text);

            assert_eq!(start, None, "{text:?}");
        }
    }

    // A probe rejects output that reads as no time.
    #[test]
    fn probe_rejects_output_that_is_not_a_time() {
        // Probe with `echo`, which prints its arguments back
        let err = probe_start("echo", Path::new("/x.mkv")).unwrap_err();

        assert!(matches!(err, Error::Probe(_)), "{err:?}");
    }

    // Waiting returns once the recorder reports that it records.
    #[test]
    fn waits_until_the_recorder_reports_recording() {
        let mut recording =
            Recording::start("sh", &sh("echo warming; echo recording; cat > /dev/null")).unwrap();

        let waited = recording.wait_for("recording", Duration::from_secs(5));

        assert_eq!(waited, Ok(()));
        assert_eq!(recording.stop(), Ok(()));
    }

    // A recorder that stays silent past the limit counts as still starting.
    #[test]
    fn a_recorder_that_never_reports_is_not_ready() {
        let mut recording = Recording::start("sh", &sh("sleep 5")).unwrap();

        let waited = recording.wait_for("recording", Duration::from_millis(100));

        assert_eq!(
            waited,
            Err(Error::NotReady {
                program: "sh".into(),
                limit: Duration::from_millis(100),
            })
        );
    }

    // A failing program's error carries what it wrote to stderr.
    #[test]
    fn a_failing_program_says_why() {
        let out = temp("encode-why");

        let err = encode("sh", &sh("echo 'Invalid chroma radius' >&2; exit 3"), &out).unwrap_err();

        assert_eq!(err.to_string(), "sh exited with 3: Invalid chroma radius");
    }

    // A recorder that exits before it records reports its exit code.
    #[test]
    fn a_recorder_that_exits_before_recording_reports_its_code() {
        let mut recording = Recording::start("sh", &sh("echo starting; exit 3")).unwrap();

        let waited = recording.wait_for("recording", Duration::from_secs(5));

        assert_eq!(
            waited,
            Err(Error::Exit {
                program: "sh".into(),
                code: Some(3),
                detail: String::new(),
            })
        );
    }

    // Waiting returns once the recorder writes its file.
    #[test]
    fn waits_until_the_recorder_writes_its_file() {
        let path = temp("writes");
        let _ = fs::remove_file(&path);
        let script = format!(
            "sleep 0.2; echo frames > '{}'; cat > /dev/null",
            path.display()
        );
        let mut recording = Recording::start("sh", &sh(&script)).unwrap();

        let waited = recording.wait_for_file(&path, Duration::from_secs(5));

        assert_eq!(waited, Ok(()));
        assert_eq!(recording.stop(), Ok(()));
    }

    // A recorder that has yet to write its file counts as still starting.
    #[test]
    fn a_recorder_that_writes_nothing_is_not_ready() {
        let path = temp("silent");
        let _ = fs::remove_file(&path);
        let mut recording = Recording::start("sh", &sh("sleep 5")).unwrap();

        let waited = recording.wait_for_file(&path, Duration::from_millis(100));

        assert_eq!(
            waited,
            Err(Error::NotReady {
                program: "sh".into(),
                limit: Duration::from_millis(100),
            })
        );
    }

    // A recorder that exits before it writes its file reports its exit code.
    #[test]
    fn a_recorder_that_exits_before_writing_reports_its_code() {
        let path = temp("exits-silent");
        let _ = fs::remove_file(&path);
        let mut recording = Recording::start("sh", &sh("exit 3")).unwrap();

        let waited = recording.wait_for_file(&path, Duration::from_secs(5));

        assert_eq!(
            waited,
            Err(Error::Exit {
                program: "sh".into(),
                code: Some(3),
                detail: String::new(),
            })
        );
    }

    // Starting a missing program reports a spawn error.
    #[test]
    fn missing_program_is_a_spawn_error() {
        let err = Recording::start("/nonexistent/ffmpeg", &[]).unwrap_err();

        assert!(matches!(err, Error::Spawn { .. }), "{err:?}");
    }
}
