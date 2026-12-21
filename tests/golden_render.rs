//! Golden frames of a rendered video: a synthetic capture with an edit file on top, rendered through ffmpeg
//! and compared at moments that each show one effect.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use common::{golden, read_png, Tolerance};
use taperec::fixture::{CAPTION, CHAPTER, EDIT_FILE, OUTPUT, TIMELINE};

/// Frames pass through ffmpeg's lossy H.264 encoder, whose output varies a little between runner CPUs along
/// fine edges (measured: max 24, p99 4, PSNR 51 dB). A wrong frame or a missing overlay differs by far more.
const FRAME: Tolerance = Tolerance {
    min_psnr: 40.0,
    max: 48,
    p99: 8,
};

/// What the edit file shows when, in the rendered video's seconds. The title holds the video in focus for
/// 0–2 s, then rests at the bottom left. The caption with ⇧⌘P holds it for 3.9–5.65 s. The zoom's effect shows
/// from 6.75 s, through the hold at 7.25–9.25 s. The speed-up plays 9.75–12.75 s, ⌘V holds the video on its own
/// for 13.75–15.5 s, and the video runs 16.5 s.
const MOMENTS: [(&str, &str); 7] = [
    ("render-title", "1.000"),
    ("render-title-glide", "1.700"),
    ("render-caption-keys", "4.800"),
    ("render-zoom-hold", "8.000"),
    ("render-speed-up", "11.000"),
    ("render-key", "14.600"),
    ("render-end", "16.200"),
];

/// Where the test writes its capture and video: `out/golden-render/`, emptied first.
fn scratch() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("out/golden-render");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs ffmpeg or ffprobe, failing the test with its output when it fails.
#[expect(
    clippy::disallowed_methods,
    reason = "golden tests drive ffmpeg directly to make captures and read frames"
)]
fn run(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The path as text, which every path of the test is.
fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// The folder and the video rendered from a synthetic capture with an edit file on top, made once for every test.
fn rendered() -> &'static (PathBuf, PathBuf) {
    static RENDERED: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    RENDERED.get_or_init(render)
}

/// Renders a synthetic capture with an edit file on top into a fresh scratch folder.
fn render() -> (PathBuf, PathBuf) {
    let dir = scratch();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    // Make ten seconds whose first frame carries 100 s on the capture clock, kept lossless so the render
    // alone shapes the frames
    let capture = dir.join("t.raw.mov");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1920x1080:rate=30",
            "-t",
            "10",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "use_metadata_tags",
            "-metadata",
            "com.taperec.start=100",
            path(&capture),
        ],
    );
    let timeline = dir.join(TIMELINE);
    fs::copy(fixtures.join("render.timeline.yaml"), &timeline).unwrap();
    let video = dir.join(OUTPUT);
    // Place one of each effect against the marks in render.timeline.yaml
    let edit = dir.join(EDIT_FILE);
    fs::write(
        &edit,
        format!(
            "version: 1
tracks:
  chapter:
    - {{ text: {CHAPTER}, from: start, until: end }}
  caption:
    - {{ text: {CAPTION}, at: shown + 900ms }}
  speed:
    - {{ length: 3s, from: waiting, until: waited }}
  hold:
    - {{ at: results + 500ms, duration: 2s }}
  zoom:
    - {{ at: results, scale: 2, from: results, until: waiting }}
"
        ),
    )
    .unwrap();
    taperec::app::render(&timeline, &video, Some(&edit)).unwrap();
    (dir, video)
}

// The rendered video lasts as long as its edit file makes it.
#[test]
fn rendered_video_lasts_as_its_edit_makes_it() {
    let (_, video) = rendered();

    let seconds: f64 = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            path(video),
        ],
    )
    .trim()
    .parse()
    .unwrap();

    assert!(
        (16.3..16.7).contains(&seconds),
        "the video lasts {seconds} s, expected 16.5 s"
    );
}

// Rendered frames at each moment match their references.
#[test]
fn rendered_frames_match_their_references() {
    let (dir, video) = rendered();
    let mut differences = Vec::new();

    // Check every moment, so one run leaves every frame that differs for review
    for (name, at) in MOMENTS {
        let frame = dir.join(format!("{name}.png"));
        run(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-y",
                "-ss",
                at,
                "-i",
                path(video),
                "-frames:v",
                "1",
                "-vf",
                "scale=480:270:flags=area,format=rgb24",
                path(&frame),
            ],
        );
        // Collect the difference of a frame that strays from its reference
        if let Err(difference) = golden(name, &read_png(&frame), FRAME) {
            differences.push(difference);
        }
    }

    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
