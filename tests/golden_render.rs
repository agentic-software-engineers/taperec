//! Golden frames of rendered videos: synthetic captures with an edit file on top, rendered through ffmpeg
//! and compared at moments that each show one effect.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{golden, read_png, Tolerance};

/// Frames pass through ffmpeg's lossy H.264 encoder, whose output varies a little between runner CPUs along
/// fine edges (measured: max 24, p99 4, PSNR 51 dB). A wrong frame or a missing overlay differs by far more.
const FRAME: Tolerance = Tolerance {
    min_psnr: 40.0,
    max: 48,
    p99: 8,
};

/// What `render.edit.yaml` shows when, in the rendered video's seconds. The card shows 0–2 s, then the bar.
/// The comment shows 3–8 s with ⇧⌘P at 4 s. The zoom lasts 5–8 s and holds its frame 5.5–7.5 s. The
/// speed-up covers 8–11 s, ⌘V comes at 12 s, and the video runs 13 s.
const MOMENTS: [(&str, &str); 6] = [
    ("render-card", "1.000"),
    ("render-comment-keys", "4.500"),
    ("render-zoom", "5.250"),
    ("render-hold", "6.500"),
    ("render-speed-up", "9.500"),
    ("render-end", "12.500"),
];

/// What `zoom-card.edit.yaml` shows when. The capture plays 0–4 s, the card holds its 4 s frame 4–6 s as the
/// zoom begins, then the bar shows over the zoomed capture to 12 s.
const ZOOM_CARD_MOMENTS: [(&str, &str); 3] = [
    ("zoom-card-before", "3.500"),
    ("zoom-card-card", "5.000"),
    ("zoom-card-after", "9.000"),
];

/// Where a test writes its capture and video: `out/<name>/`, emptied first.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("out").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The fixtures beside the golden images.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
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

fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Writes ten seconds whose first frame carries 100 s on the capture clock, kept lossless so only the render
/// itself can change the frames. `frames` picks the frames kept, for a capture that changes only now and then.
fn capture(dir: &Path, frames: &str) -> PathBuf {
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
            "-vf",
            &format!("select='{frames}'"),
            "-fps_mode",
            "vfr",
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
    capture
}

/// Renders the capture in `dir` with the timeline and edit fixtures named `name`.
fn render(dir: &Path, name: &str) -> PathBuf {
    let timeline = dir.join("t.timeline.yaml");
    fs::copy(fixtures().join(format!("{name}.timeline.yaml")), &timeline).unwrap();
    let video = dir.join("t.mp4");
    let edit = fixtures().join(format!("{name}.edit.yaml"));
    taperec::app::render(&timeline, &video, Some(&edit)).unwrap();
    video
}

/// How long `video` lasts, in seconds.
fn duration(video: &Path) -> f64 {
    run(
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
    .unwrap()
}

/// The differences between the frame at each moment and its golden image. Every moment is checked, so one
/// run leaves every frame that differs for review.
fn compare(dir: &Path, video: &Path, moments: &[(&str, &str)]) -> Vec<String> {
    let mut differences = Vec::new();
    for (name, at) in moments {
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
        if let Err(difference) = golden(name, &read_png(&frame), FRAME) {
            differences.push(difference);
        }
    }
    differences
}

/// Checks that `video` lasts `expected` seconds, give or take a few frames, and shows the moments' golden
/// frames, reporting every difference at once.
fn check(dir: &Path, video: &Path, expected: f64, moments: &[(&str, &str)]) {
    let mut differences = compare(dir, video, moments);
    let seconds = duration(video);
    if (seconds - expected).abs() > 0.2 {
        differences.push(format!(
            "the video lasts {seconds} s, expected {expected} s"
        ));
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn rendered_frames_match_their_references() {
    let dir = scratch("golden-render");
    capture(&dir, "1");
    let video = render(&dir, "render");

    check(&dir, &video, 13.0, &MOMENTS);
}

/// A card holds the frame where its chapter starts, also when a zoom starts there in a capture that changes
/// only now and then, as screen captures do.
#[test]
fn a_card_holds_its_chapter_start_under_a_zoom() {
    let dir = scratch("golden-zoom-card");
    // Every frame for 3 s, then three a second.
    capture(&dir, "lt(t,3)+not(mod(n,10))");
    let video = render(&dir, "zoom-card");

    check(&dir, &video, 12.0, &ZOOM_CARD_MOMENTS);
}
