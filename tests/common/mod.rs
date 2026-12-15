//! Golden images: an image drawn or rendered now, compared with a reference PNG kept in `tests/golden/`.
//!
//! A mismatch writes the image and an amplified difference to `out/golden-failures/` for review.
//! `TAPEREC_BLESS=1` writes the references instead, to be reviewed in the pull request's diff.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use taperec::overlay::{self, Image};

/// A reference must stay small enough to review and to keep in the repository.
const MAX_BYTES: u64 = 100 * 1024;

/// How far an image may stray from its reference, per 8-bit channel.
#[derive(Debug, Clone, Copy)]
pub struct Tolerance {
    /// The least peak signal-to-noise ratio, in dB.
    pub min_psnr: f64,
    /// The largest difference of any channel.
    pub max: u8,
    /// The largest difference of 99 % of channels.
    pub p99: u8,
}

/// How two images differ, per 8-bit channel.
#[derive(Debug, Clone, Copy)]
pub struct Diff {
    /// The largest difference.
    pub max: u8,
    /// The difference 99 % of channels stay within.
    pub p99: u8,
    /// The peak signal-to-noise ratio in dB, infinite for equal images.
    pub psnr: f64,
}

impl Diff {
    /// Whether the difference stays within every bound of the tolerance.
    fn within(&self, tolerance: Tolerance) -> bool {
        self.psnr >= tolerance.min_psnr && self.max <= tolerance.max && self.p99 <= tolerance.p99
    }
}

/// The difference of two images of one size.
fn diff(a: &Image, b: &Image) -> Diff {
    let mut histogram = [0_u64; 256];
    let mut squares = 0.0_f64;
    // Count each channel's difference and sum its square
    for (x, y) in a.rgba.iter().zip(&b.rgba) {
        let d = x.abs_diff(*y);
        histogram[usize::from(d)] += 1;
        squares += f64::from(d) * f64::from(d);
    }
    let count: u64 = histogram.iter().sum();
    let max = (0..=255_u8)
        .rev()
        .find(|&d| histogram[usize::from(d)] > 0)
        .unwrap_or(0);
    let mut seen = 0;
    let p99 = (0..=255_u8)
        .find(|&d| {
            seen += histogram[usize::from(d)];
            seen * 100 >= count * 99
        })
        .unwrap_or(max);
    let mse = squares / f64::from(u32::try_from(count.max(1)).unwrap_or(u32::MAX));
    // Take equal images as infinitely close
    let psnr = if mse == 0.0 {
        f64::INFINITY
    } else {
        // Measure the peak signal against the mean error in dB
        10.0 * (255.0 * 255.0 / mse).log10()
    };
    Diff { max, p99, psnr }
}

/// Reads an 8-bit RGB or RGBA PNG.
pub fn read_png(path: &Path) -> Image {
    let file = File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    buffer.truncate(info.buffer_size());
    // Take RGBA as it is, give RGB a full alpha, and refuse every other colour type
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        other => panic!("{}: unexpected colour type {other:?}", path.display()),
    };
    Image {
        width: info.width,
        height: info.height,
        rgba,
    }
}

/// Whether `TAPEREC_BLESS` asks to write the references instead of comparing.
#[expect(
    clippy::disallowed_methods,
    reason = "blessing is a developer's switch around the tests, not taperec configuration"
)]
fn blessing() -> bool {
    std::env::var("TAPEREC_BLESS").is_ok_and(|v| v == "1")
}

/// Checks `image` against `tests/golden/<name>.png` within `tolerance`, explaining any difference.
pub fn golden(name: &str, image: &Image, tolerance: Tolerance) -> Result<(), String> {
    let reference = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    // Write the reference in place of a comparison when blessing
    if blessing() {
        fs::create_dir_all(reference.parent().unwrap()).unwrap();
        overlay::write_png(image, &reference).unwrap();
        let bytes = fs::metadata(&reference).unwrap().len();
        assert!(
            bytes <= MAX_BYTES,
            "{name}.png is {bytes} bytes; draw a smaller crop or shrink it"
        );
        return Ok(());
    }
    let failures = Path::new(env!("CARGO_MANIFEST_DIR")).join("out/golden-failures");
    fs::create_dir_all(&failures).unwrap();
    // Offer the image found as the candidate reference, such as from a CI artifact, while the reference is missing
    if !reference.exists() {
        overlay::write_png(image, &failures.join(format!("{name}.png"))).unwrap();
        return Err(format!(
            "no reference tests/golden/{name}.png; review out/golden-failures/{name}.png and commit it \
             there, or run with TAPEREC_BLESS=1"
        ));
    }
    let expected = read_png(&reference);
    let sized = (expected.width, expected.height) == (image.width, image.height);
    let found = sized.then(|| diff(&expected, image));
    // Pass an image of the same size within the tolerance
    if found.is_some_and(|d| d.within(tolerance)) {
        return Ok(());
    }
    overlay::write_png(image, &failures.join(format!("{name}.png"))).unwrap();
    // Write the amplified difference when both images share a size
    if sized {
        let amplified = Image {
            width: image.width,
            height: image.height,
            rgba: expected
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .zip(image.rgba.as_chunks::<4>().0)
                .flat_map(|(e, a)| {
                    let d = |c: usize| e[c].abs_diff(a[c]).saturating_mul(8);
                    [d(0).max(d(3)), d(1).max(d(3)), d(2).max(d(3)), 255]
                })
                .collect(),
        };
        overlay::write_png(&amplified, &failures.join(format!("{name}.diff.png"))).unwrap();
    }
    Err(format!(
        "{name} differs from its reference: {}; see out/golden-failures/{name}.png and its .diff.png",
        found.map_or_else(
            || format!(
                "{}x{} against {}x{}",
                image.width, image.height, expected.width, expected.height
            ),
            |d| format!("max {}, p99 {}, PSNR {:.1} dB", d.max, d.p99, d.psnr)
        )
    ))
}
