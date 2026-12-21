//! Golden images of the overlays taperec draws itself: moments announced in focus, and elements at rest.

mod common;

use common::{golden, Tolerance};
use taperec::fixture::{CAPTION, OTHER_CHAPTER};
use taperec::overlay::{self, Icon, Image, Look, Mask, Part, Row};

/// Drawn by taperec alone: equal but for float rounding across CPUs.
const OVERLAY: Tolerance = Tolerance {
    min_psnr: 60.0,
    max: 2,
    p99: 0,
};

/// Checks an overlay against its reference.
fn assert_golden(name: &str, image: &Image) {
    // Fail with the difference the comparison explains
    if let Err(difference) = golden(name, image, OVERLAY) {
        panic!("{difference}");
    }
}

/// The rows `top..top + height` of `image`.
fn crop_rows(image: &Image, top: u32, height: u32) -> Image {
    let row = usize::try_from(image.width).unwrap() * 4;
    let start = usize::try_from(top).unwrap() * row;
    let end = start + usize::try_from(height).unwrap() * row;
    Image {
        width: image.width,
        height,
        rgba: image.rgba[start..end].to_vec(),
    }
}

/// `image` shrunk by `factor` in each direction, each pixel the mean of the block it covers.
fn shrink(image: &Image, factor: u32) -> Image {
    let (width, height) = (image.width / factor, image.height / factor);
    let index = |x: u32, y: u32| usize::try_from((y * image.width + x) * 4).unwrap();
    let mut rgba = Vec::with_capacity(usize::try_from(width * height * 4).unwrap());
    // Walk every row of the shrunk image
    for y in 0..height {
        // Walk every pixel of the row
        for x in 0..width {
            // Average each channel over the block the pixel covers
            for channel in 0..4 {
                let sum: u32 = (0..factor * factor)
                    .map(|i| {
                        let at = index(x * factor + i % factor, y * factor + i / factor) + channel;
                        u32::from(image.rgba[at])
                    })
                    .sum();
                rgba.push(u8::try_from(sum / (factor * factor)).unwrap());
            }
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// A row of `parts` at `size` pixels per em, centred on (`x`, `y`) and fully opaque.
fn row(parts: Vec<Part>, size: u16, x: i32, y: i32) -> Row {
    Row {
        parts,
        centre: (x, y),
        size: size * 10,
        alpha: 255,
    }
}

/// The mask as an RGBA image, its level in every colour channel, for the comparison.
fn gray(mask: &Mask) -> Image {
    Image {
        width: mask.width,
        height: mask.height,
        rgba: mask.luma.iter().flat_map(|&l| [l, l, l, 255]).collect(),
    }
}

/// A caption over its shortcut's keycaps, announced in the centre with full focus.
fn announced() -> Look {
    Look {
        focus: 255,
        rows: vec![
            row(vec![Part::Label(CAPTION.into())], 64, 960, 500),
            row(
                vec![
                    Part::Key("⌃".into()),
                    Part::Key("⌘".into()),
                    Part::Key("F".into()),
                ],
                64,
                960,
                640,
            ),
        ],
    }
}

// An announced caption over its keycaps matches its reference: the footage dimmed, each part on a platter.
#[test]
fn look_with_a_caption_and_keys_announced() {
    let look = announced();

    let layers = overlay::draw(&look).unwrap();

    assert_golden("look-announce", &shrink(&layers.paint, 2));
}

// The mask of an announced caption over its keycaps matches its reference.
#[test]
fn mask_of_a_caption_and_keys_announced() {
    let look = announced();

    let layers = overlay::draw(&look).unwrap();

    assert_golden("look-announce-mask", &shrink(&gray(&layers.mask), 4));
}

// The title and an effect at rest match their reference: the title bottom left, the effect bottom right.
#[test]
fn look_with_the_title_and_an_effect_at_rest() {
    let title = vec![Part::Label(OTHER_CHAPTER.into())];
    let effect = vec![Part::Icon(Icon::FastForward), Part::Unit("9 s".into())];
    let half = |parts: &[Part]| {
        let width = overlay::row_width(parts, 30.0).unwrap();
        format!("{:.0}", width / 2.0).parse::<i32>().unwrap()
    };
    let look = Look {
        focus: 0,
        rows: vec![
            row(title.clone(), 30, 48 + half(&title), 1080 - 48 - 29),
            row(
                effect.clone(),
                30,
                1920 - 48 - half(&effect),
                1080 - 48 - 29,
            ),
        ],
    };

    let layers = overlay::draw(&look).unwrap();

    assert_golden("look-rest", &crop_rows(&layers.paint, 960, 120));
}

// A label too wide for the screen ends in an ellipsis within it.
#[test]
fn look_cuts_a_long_label_short() {
    let look = Look {
        focus: 0,
        rows: vec![row(vec![Part::Label("word ".repeat(200))], 30, 960, 540)],
    };

    let layers = overlay::draw(&look).unwrap();

    assert_golden("look-ellipsis", &crop_rows(&layers.paint, 500, 80));
}
