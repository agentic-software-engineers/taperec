//! Golden images of the overlays taperec draws itself: the bar in its states and a chapter's card.

mod common;

use std::time::Duration;

use common::{golden, Tolerance};
use taperec::edit::{BarSettings, Edge};
use taperec::overlay::{self, Icon, Image, Run, BAR_HEIGHT};
use taperec::scene::BarState;
use taperec::warp;

/// Drawn by taperec alone: equal but for float rounding across CPUs.
const OVERLAY: Tolerance = Tolerance {
    min_psnr: 60.0,
    max: 2,
    p99: 0,
};

/// Checks an overlay against its reference.
fn assert_golden(name: &str, image: &Image) {
    if let Err(difference) = golden(name, image, OVERLAY) {
        panic!("{difference}");
    }
}

fn top() -> BarSettings {
    BarSettings {
        at: Edge::Top,
        offset: 0,
        card: Duration::from_secs(2),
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
    for y in 0..height {
        for x in 0..width {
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

/// The bar for `state`, cut to its band.
fn band(state: &BarState, settings: &BarSettings) -> Image {
    let image = overlay::bar(state, settings).unwrap();
    crop_rows(&image, overlay::bar_top(settings), BAR_HEIGHT)
}

#[test]
fn bar_with_a_chapter() {
    let state = BarState {
        chapter: Some("1/3 · Install Docker Desktop".into()),
        ..BarState::default()
    };
    assert_golden("bar-chapter", &band(&state, &top()));
}

#[test]
fn bar_with_every_zone() {
    let state = BarState {
        chapter: Some("3/3 · Reopen o3s in its cage".into()),
        comment: Some("Only allowlisted hosts answer".into()),
        effects: vec![
            warp::caption("Building the cage", Duration::from_secs(14 * 60 + 20)),
            vec![Run::Icon(Icon::ZoomIn), Run::Text("  1.75×".into())],
        ],
        keys: vec![vec!["⌘".into(), "V".into()]],
    };
    assert_golden("bar-every-zone", &band(&state, &top()));
}

#[test]
fn bar_with_keycaps() {
    let state = BarState {
        chapter: Some("2/3 · VS Code".into()),
        keys: vec![
            vec!["⇧".into(), "⌘".into(), "P".into()],
            vec!["⌘".into(), "V".into()],
            vec!["⏎".into()],
        ],
        ..BarState::default()
    };
    assert_golden("bar-keycaps", &band(&state, &top()));
}

#[test]
fn bar_cuts_long_text_short() {
    let state = BarState {
        chapter: Some("A chapter title far too long for the zone it sits in".into()),
        comment: Some("word ".repeat(60)),
        ..BarState::default()
    };
    assert_golden("bar-ellipsis", &band(&state, &top()));
}

#[test]
fn bar_at_the_bottom_with_an_offset() {
    let settings = BarSettings {
        at: Edge::Bottom,
        offset: 100,
        card: Duration::from_secs(2),
    };
    let state = BarState {
        chapter: Some("Along the bottom".into()),
        ..BarState::default()
    };
    let image = overlay::bar(&state, &settings).unwrap();
    // The band and a little of the clear screen around it, so a shifted bar shows.
    let around = crop_rows(&image, overlay::bar_top(&settings) - 8, BAR_HEIGHT + 16);
    assert_golden("bar-bottom-offset", &around);
}

#[test]
fn card_dims_the_screen_around_its_title() {
    let image = overlay::card("2/3 · Install VS Code and Dev Containers").unwrap();
    assert_golden("card", &shrink(&image, 4));
}
