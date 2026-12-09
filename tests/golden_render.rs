//! Golden frames of a rendered video: a synthetic capture with an edit file on top, rendered through ffmpeg
//! and compared at moments that each show one effect.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{golden, read_png, Tolerance};
use taperec::fixture::{CHAPTER, COMMENT, EDIT_FILE, LABEL, OUTPUT, TIMELINE};

/// Frames pass through ffmpeg's lossy H.264 encoder, whose output varies a little between runner CPUs along
/// fine edges (measured: max 24, p99 4, PSNR 51 dB). A wrong frame or a missing overlay differs by far more.
const FRAME: Tolerance = Tolerance {
    min_psnr: 40.0,
    max: 48,
    p99: 8,
};

/// What the edit file shows when, in the rendered video's seconds. The card shows 0–2 s, then the bar. The
/// comment shows 3–8 s with ⇧⌘P at 4 s. The zoom lasts 5–8 s and holds its frame 5.5–7.5 s. The speed-up
/// covers 8–11 s, ⌘V comes at 12 s, and the video runs 13 s.
const MOMENTS: [(&str, &str); 6] = [
    ("render-card", "1.000"),
    ("render-comment-keys", "4.500"),
    ("render-zoom", "5.250"),
    ("render-hold", "6.500"),
    ("render-speed-up", "9.500"),
    ("render-end", "12.500"),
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

// Rendered frames at each moment match their references.
#[test]
fn rendered_frames_match_their_references() {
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
  comment:
    - {{ text: {COMMENT}, from: shown, until: waiting }}
  speed:
    - {{ label: {LABEL}, length: 3s, from: waiting, until: waited }}
  hold:
    - {{ at: results + 500ms, duration: 2s }}
  zoom:
    - {{ at: results, scale: 2, from: results, until: waiting }}
"
        ),
    )
    .unwrap();
    taperec::app::render(&timeline, &video, Some(&edit)).unwrap();

    let seconds: f64 = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            path(&video),
        ],
    )
    .trim()
    .parse()
    .unwrap();
    assert!(
        (12.8..13.2).contains(&seconds),
        "the video lasts {seconds} s, expected 13 s"
    );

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
                path(&video),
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
