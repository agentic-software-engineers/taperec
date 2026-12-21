//! The overlays laid over the video, drawn in Rust with bundled fonts, the same on every machine: rows of
//! platters, one for each label, keycap, icon and measure, in two layers. The paint carries the dim, shadows,
//! the platters' veil and the text; the mask lets a blurred copy of the video through, for focus and for the
//! platters' material.
//!
//! Text is set in Inter and shaped with `HarfRust`, so it kerns as the font asks. Icons come from the Lucide
//! icon font. Both fonts ship inside the binary.

use std::fmt;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::OnceLock;

use ab_glyph_rasterizer::{point, Point, Rasterizer};
use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use skrifa::font::glyph::outline::ControlBoundsSink;
use skrifa::{DrawMemory, Font, GlyphId, PathSink, ScalerFont};

/// Inter Bold, under the SIL Open Font License 1.1 (`assets/fonts/LICENSE-inter`).
const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
/// The icons taperec draws from the Lucide font, cut by `assets/fonts/subset.sh`, under the ISC license
/// (`assets/fonts/LICENSE-lucide`).
const LUCIDE: &[u8] = include_bytes!("../assets/fonts/lucide.ttf");

/// The video's size in pixels.
const SCREEN: (u32, u32) = (1920, 1080);
/// The platters' tint, a near black, laid over the blurred footage.
const TINT: [u8; 3] = [28, 28, 30];
/// How strongly the tint veils the blurred footage on a platter.
const VEIL: f32 = 0.55;
/// How far focus dims the footage.
const DIM: f32 = 0.45;
/// A platter's height, in text sizes.
const PLATTER_HEIGHT: f32 = 1.9;
/// A platter's corner radius, in platter heights.
const PLATTER_RADIUS: f32 = 0.42;
/// Space between two platters of a row, in text sizes.
const PLATTER_GAP: f32 = 0.28;
/// Room beside a word on its platter, in text sizes.
const WORD_ROOM: f32 = 1.6;
/// Room beside a keycap's label on its platter, in text sizes.
const KEY_ROOM: f32 = 1.0;
/// How dark a platter's shadow is.
const SHADOW: f32 = 0.27;
/// How far a shadow falls below its platter and how far it spreads, in text sizes.
const SHADOW_DROP: f32 = 0.2;
const SHADOW_SPREAD: f32 = 0.45;
/// The secondary text's colour and opacity, for an effect's measure.
const SECONDARY: [u8; 3] = [235, 235, 245];
const SECONDARY_OPACITY: f32 = 0.59;
/// The superellipse exponent of a platter's corners: continuous curvature, as iOS draws them.
const CORNER_EXPONENT: f32 = 5.0;
/// Straight segments traced along each corner.
const CORNER_STEPS: u32 = 12;

/// An icon of the Lucide font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    /// Two triangles pointing right, for a fast-forwarded stretch.
    FastForward,
    /// A magnifying glass with a plus, for a zoomed view.
    ZoomIn,
}

impl Icon {
    /// Its codepoint in the Lucide font. `assets/fonts/subset.sh` keeps each one an icon uses.
    fn codepoint(self) -> char {
        // Pick the icon's glyph in the font
        match self {
            Self::FastForward => '\u{e0bd}',
            Self::ZoomIn => '\u{e1b6}',
        }
    }
}

/// A piece of an overlay's line: text or an icon.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Run {
    /// Text set in Inter.
    Text(String),
    /// An icon.
    Icon(Icon),
}

/// An RGBA image with straight alpha, row by row from the top-left corner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Four bytes per pixel.
    pub rgba: Vec<u8>,
}

/// One part of a row, each on a platter of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Part {
    /// Text that explains, e.g. a chapter's title or a step's caption.
    Label(String),
    /// One keycap's label, e.g. `⌘`.
    Key(String),
    /// An effect's icon.
    Icon(Icon),
    /// An effect's measure, e.g. `9 s` or `2×`, in secondary text.
    Unit(String),
}

/// A row of platters centred on a point of the screen, at a text size and an opacity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Row {
    /// Its platters, left to right.
    pub parts: Vec<Part>,
    /// Its centre in screen pixels, as (x, y).
    pub centre: (i32, i32),
    /// Its text size in tenths of a pixel per em, so sizes compare exactly.
    pub size: u16,
    /// How opaque it is, 0 to 255.
    pub alpha: u8,
}

/// Everything the overlays show on one frame: how far the footage steps back into focus, and the rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Look {
    /// How strongly the footage is blurred and dimmed behind an announcement, 0 to 255.
    pub focus: u8,
    /// The rows, drawn in order.
    pub rows: Vec<Row>,
}

/// The two layers of a look. The mask lets the blurred footage through, the paint lies on top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layers {
    /// The dim, shadows, the platters' veil and the text, over a transparent screen.
    pub paint: Image,
    /// How much of the blurred footage shows at each pixel: the focus everywhere and each platter's body.
    pub mask: Mask,
}

/// A gray image, one byte per pixel, row by row from the top-left corner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// One byte per pixel.
    pub luma: Vec<u8>,
}

/// Why drawing an overlay failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An unreadable bundled font.
    Font(&'static str),
    /// Shaping text failed.
    Shape(String),
    /// Writing the PNG failed.
    Write(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Describe each failure with its detail
        match self {
            Self::Font(name) => write!(f, "the bundled font {name} cannot be read"),
            Self::Shape(detail) => write!(f, "shaping overlay text failed: {detail}"),
            Self::Write(detail) => write!(f, "writing an overlay failed: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

/// The bundled fonts, read once.
struct Fonts {
    text: Font,
    icons: Font,
}

fn fonts() -> Result<&'static Fonts, Error> {
    static FONTS: OnceLock<Option<Fonts>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            Some(Fonts {
                text: Font::new(INTER, 0)?,
                icons: Font::new(LUCIDE, 0)?,
            })
        })
        .as_ref()
        .ok_or(Error::Font("Inter or Lucide"))
}

/// The two layers of `look`: the footage dimmed for focus, then each row as a line of platters with soft
/// shadows, a tinted veil over the blurred footage, and white text.
///
/// # Errors
///
/// An unreadable bundled font, or text that fails to shape.
pub fn draw(look: &Look) -> Result<Layers, Error> {
    let mut paint = gap();
    let focus = f32::from(look.focus) / 255.0;
    let mut mask = Mask::filled(SCREEN.0, SCREEN.1, look.focus);
    let (width, height) = (f32_of(SCREEN.0), f32_of(SCREEN.1));
    paint.fill(&rectangle(width, height, 0.0), [0, 0, 0], DIM * focus);
    // Lay each row over the dimmed footage
    for row in &look.rows {
        draw_row(&mut paint, &mut mask, row)?;
    }
    Ok(Layers { paint, mask })
}

/// The width a row of `parts` takes at text size `size`, its platters and the gaps between them.
///
/// # Errors
///
/// An unreadable bundled font, or text that fails to shape.
pub fn row_width(parts: &[Part], size: f32) -> Result<f32, Error> {
    let platters = platters(parts, size)?;
    let gaps = f32_of(u32::try_from(platters.len().saturating_sub(1)).unwrap_or(0));
    Ok(platters.iter().map(|(_, width)| width).sum::<f32>() + gaps * PLATTER_GAP * size)
}

/// Each part shaped at `size` with its platter's width. Words fit the screen's width, cut short with "…".
fn platters(parts: &[Part], size: f32) -> Result<Vec<(Line, f32)>, Error> {
    let height = PLATTER_HEIGHT * size;
    let room = f32_of(SCREEN.0) - 2.0 * height;
    parts
        .iter()
        .map(|part| {
            // Shape each part and size its platter by its kind
            Ok(match part {
                Part::Label(text) | Part::Unit(text) => {
                    let line = fitted(&[Run::Text(text.clone())], size, room)?;
                    let width = (line.advance + WORD_ROOM * size).max(height);
                    (line, width)
                }
                Part::Key(label) => {
                    let line = Line::shape(&[Run::Text(label.clone())], size)?;
                    let width = (line.advance + KEY_ROOM * size).max(height);
                    (line, width)
                }
                Part::Icon(icon) => (Line::shape(&[Run::Icon(*icon)], size)?, height),
            })
        })
        .collect()
}

/// Draws `row`: each platter's shadow, its body into the mask, its veil, then its text centred on it. Text
/// comes in after its platter, so it never shows on bare footage.
fn draw_row(paint: &mut Image, mask: &mut Mask, row: &Row) -> Result<(), Error> {
    let size = f32::from(row.size) / 10.0;
    let alpha = f32::from(row.alpha) / 255.0;
    let shown = ((alpha - 0.3) / 0.7).clamp(0.0, 1.0);
    let height = PLATTER_HEIGHT * size;
    let radius = PLATTER_RADIUS * height;
    let (cx, cy) = (signed(row.centre.0), signed(row.centre.1));
    let top = cy - height / 2.0;
    let mut left = cx - row_width(&row.parts, size)? / 2.0;
    let cap = TextMetrics::at(size)?.cap;
    // Draw each part on its own platter
    for (part, (line, width)) in row.parts.iter().zip(platters(&row.parts, size)?) {
        let mut body = squircle(width, height, radius);
        body.translate(left, top);
        paint.shadow(
            &body,
            SHADOW_DROP * size,
            SHADOW_SPREAD * size,
            SHADOW * alpha,
        );
        mask.raise(&body, alpha);
        paint.fill(&body, TINT, VEIL * alpha);
        // Colour units in the secondary tone and every other part in white
        let (colour, opacity) = match part {
            Part::Unit(_) => (SECONDARY, SECONDARY_OPACITY * shown),
            _ => ([255, 255, 255], shown),
        };
        let start = left + (width - line.advance) / 2.0;
        paint.fill(&line.glyphs(start, cy + cap / 2.0)?, colour, opacity);
        left += width + PLATTER_GAP * size;
    }
    Ok(())
}

/// A `width`×`height` box at the image's top-left corner with continuous corners of `radius`: each corner a
/// quarter superellipse, so the curve flows into the straight sides.
fn squircle(width: f32, height: f32, radius: f32) -> Shape {
    let r = radius.min(width / 2.0).min(height / 2.0);
    let exponent = 2.0 / CORNER_EXPONENT;
    // A point of the corner around (cx, cy) at angle `t`, towards the corner's sides by (sx, sy)
    let corner = |cx: f32, cy: f32, sx: f32, sy: f32, t: f32| {
        let (sin, cos) = t.sin_cos();
        point(
            cx + sx * r * cos.max(0.0).powf(exponent),
            cy + sy * r * sin.max(0.0).powf(exponent),
        )
    };
    let quarter = std::f32::consts::FRAC_PI_2;
    let angles: Vec<f32> = (0..=CORNER_STEPS)
        .map(|step| quarter * f32_of(step) / f32_of(CORNER_STEPS))
        .collect();
    let mut points = Vec::new();
    // Trace the corners clockwise from the top right, each from one side to the next
    for (cx, cy, sx, sy, rising) in [
        (width - r, r, 1.0, -1.0, false),
        (width - r, height - r, 1.0, 1.0, true),
        (r, height - r, -1.0, 1.0, false),
        (r, r, -1.0, -1.0, true),
    ] {
        // Walk the angle up or down so the outline keeps its direction
        let walk: Vec<f32> = if rising {
            angles.clone()
        } else {
            angles.iter().rev().copied().collect()
        };
        points.extend(walk.into_iter().map(|t| corner(cx, cy, sx, sy, t)));
    }
    let closed = points.iter().copied().cycle().skip(1);
    Shape(
        points
            .iter()
            .zip(closed)
            .map(|(from, to)| Curve::Line(*from, to))
            .collect(),
    )
}

/// `runs` shaped at `size`, cut short with "…" until they fit `room`.
fn fitted(runs: &[Run], size: f32, room: f32) -> Result<Line, Error> {
    let mut runs = runs.to_vec();
    let mut line = Line::shape(&runs, size)?;
    // Shorten the text until the line fits
    while line.advance > room && shorten_longest_text(&mut runs) {
        line = Line::shape(&runs, size)?;
    }
    Ok(line)
}

/// Cuts the longest text by one character, ending it in "…". Returns whether any text was left to cut.
fn shorten_longest_text(runs: &mut [Run]) -> bool {
    let longest = runs
        .iter_mut()
        // Take the text runs and pass over the icons
        .filter_map(|run| match run {
            Run::Text(text) => Some(text),
            Run::Icon(_) => None,
        })
        .filter(|text| text.trim_end_matches('…').chars().count() > 1)
        .max_by_key(|text| text.chars().count());
    // Stop once the text is as short as it gets
    let Some(text) = longest else {
        return false;
    };
    let mut kept: String = text.trim_end_matches('…').to_owned();
    kept.pop();
    *text = format!("{}…", kept.trim_end());
    true
}

/// The screen, fully transparent: what the overlays' stream shows between overlays.
#[must_use]
pub fn gap() -> Image {
    Image::new(SCREEN.0, SCREEN.1)
}

/// Writes `image` as a PNG to `path`.
///
/// # Errors
///
/// A failure creating or writing the file.
pub fn write_png(image: &Image, path: &Path) -> Result<(), Error> {
    write(
        path,
        image.width,
        image.height,
        png::ColorType::Rgba,
        &image.rgba,
    )
}

/// Writes `mask` as a gray PNG to `path`.
///
/// # Errors
///
/// A failure creating or writing the file.
pub fn write_mask(mask: &Mask, path: &Path) -> Result<(), Error> {
    write(
        path,
        mask.width,
        mask.height,
        png::ColorType::Grayscale,
        &mask.luma,
    )
}

/// Writes 8-bit pixels of `colour` to a PNG at `path`, compressed fast: the overlays are written once and
/// read once.
fn write(
    path: &Path,
    width: u32,
    height: u32,
    colour: png::ColorType,
    data: &[u8],
) -> Result<(), Error> {
    let error = |detail: String| Error::Write(format!("{}: {detail}", path.display()));
    let file = File::create(path).map_err(|e| error(e.to_string()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(colour);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| error(e.to_string()))?;
    writer
        .write_image_data(data)
        .map_err(|e| error(e.to_string()))?;
    writer.finish().map_err(|e| error(e.to_string()))
}

impl Image {
    /// A transparent image.
    fn new(width: u32, height: u32) -> Self {
        let size = usize::try_from(u64::from(width) * u64::from(height) * 4).unwrap_or(0);
        Self {
            width,
            height,
            rgba: vec![0; size],
        }
    }

    /// Paints `colour` at `opacity` through the coverage of `shape`, over what lies beneath. Only the
    /// shape's bounds on the image are rasterized.
    fn fill(&mut self, shape: &Shape, colour: [u8; 3], opacity: f32) {
        let width = self.width;
        rasterize(shape, self.width, self.height, |x, y, coverage| {
            let index = as_index(y * width + x) * 4;
            // Blend each covered pixel that lies on the image
            if let Some(pixel) = self.rgba.get_mut(index..index + 4) {
                blend(pixel, colour, coverage * opacity);
            }
        });
    }

    /// Lays a soft black shadow of `shape`, `drop` pixels below it and spread over about `spread` pixels, at
    /// `opacity`. Only the shadow's own region is blurred.
    fn shadow(&mut self, shape: &Shape, drop: f32, spread: f32, opacity: f32) {
        let Some((left, top, right, bottom)) = shape.bounds() else {
            return;
        };
        let pad = (spread * 2.0).ceil();
        let (x0, y0) = ((left - pad).floor(), (top + drop - pad).floor());
        let columns = whole((right - left + 2.0 * pad).ceil()) + 2;
        let rows = whole((bottom - top + 2.0 * pad).ceil()) + 2;
        let mut local = Shape(shape.0.clone());
        local.translate(-x0, drop - y0);
        let mut cover = vec![0.0_f32; as_index(columns * rows)];
        rasterize(&local, columns, rows, |x, y, coverage| {
            // Keep each pixel's coverage for the blur
            if let Some(cell) = cover.get_mut(as_index(y * columns + x)) {
                *cell = coverage;
            }
        });
        let radius = whole((spread / 3.0).round()).max(1);
        // Approach a Gaussian with three box blurs
        for _ in 0..3 {
            box_blur(&mut cover, columns, rows, radius);
        }
        // Darken each pixel under the shadow
        for (index, coverage) in cover.iter().enumerate() {
            let (x, y) = (
                u32::try_from(index).unwrap_or(0) % columns,
                u32::try_from(index).unwrap_or(0) / columns,
            );
            let (px, py) = (x0 + f32_of(x), y0 + f32_of(y));
            // Blend the pixels that lie on the image
            if *coverage > 0.0
                && px >= 0.0
                && py >= 0.0
                && px < f32_of(self.width)
                && py < f32_of(self.height)
            {
                let at = as_index(whole(py) * self.width + whole(px)) * 4;
                // Blend the pixel the index points at
                if let Some(pixel) = self.rgba.get_mut(at..at + 4) {
                    blend(pixel, [0, 0, 0], coverage * opacity);
                }
            }
        }
    }
}

impl Mask {
    /// A mask of one level throughout.
    fn filled(width: u32, height: u32, level: u8) -> Self {
        Self {
            width,
            height,
            luma: vec![level; as_index(width * height)],
        }
    }

    /// Raises each pixel under `shape` to at least its coverage times `opacity`.
    fn raise(&mut self, shape: &Shape, opacity: f32) {
        let width = self.width;
        rasterize(shape, self.width, self.height, |x, y, coverage| {
            // Keep the brighter of the two levels
            if let Some(level) = self.luma.get_mut(as_index(y * width + x)) {
                *level = (*level).max(byte(coverage * opacity * 255.0));
            }
        });
    }
}

/// Hands every pixel `shape` covers within a `width`×`height` image to `each`, as (x, y, coverage from 0
/// to 1). Only the shape's bounds are rasterized.
fn rasterize(shape: &Shape, width: u32, height: u32, mut each: impl FnMut(u32, u32, f32)) {
    // Pass over an empty shape
    let Some((left, top, right, bottom)) = shape.bounds() else {
        return;
    };
    let left = left.floor().max(0.0);
    let top = top.floor().max(0.0);
    let right = right.ceil().min(f32_of(width));
    let bottom = bottom.ceil().min(f32_of(height));
    // Stop when the shape lies off the image
    if right <= left || bottom <= top {
        return;
    }
    let (x0, y0) = (whole(left), whole(top));
    let (columns, rows) = (whole(right) - x0, whole(bottom) - y0);
    let mut raster = Rasterizer::new(as_index(columns), as_index(rows));
    let shift = |p: Point| point(p.x - left, p.y - top);
    // Trace every outline into the rasterizer
    for curve in &shape.0 {
        // Hand each segment over by its kind
        match *curve {
            Curve::Line(from, to) => raster.draw_line(shift(from), shift(to)),
            Curve::Cubic(from, c1, c2, to) => {
                raster.draw_cubic(shift(from), shift(c1), shift(c2), shift(to));
            }
            Curve::Quad(from, control, to) => {
                raster.draw_quad(shift(from), shift(control), shift(to));
            }
        }
    }
    raster.for_each_pixel_2d(|x, y, coverage| {
        // Hand over the pixels the shape touches
        if coverage > 0.0 {
            each(x0 + x, y0 + y, coverage.min(1.0));
        }
    });
}

/// Blurs `cells`, a `columns`×`rows` grid, with a box `radius` cells wide each way, along rows then columns.
fn box_blur(cells: &mut [f32], columns: u32, rows: u32, radius: u32) {
    let (columns, rows) = (as_index(columns).max(1), as_index(rows));
    let radius = as_index(radius);
    // Average along each row
    for row in cells.chunks_mut(columns) {
        let blurred = blur_line(row, radius);
        row.copy_from_slice(&blurred);
    }
    // Average along each column
    for column in 0..columns {
        let line: Vec<f32> = cells
            .iter()
            .skip(column)
            .step_by(columns)
            .take(rows)
            .copied()
            .collect();
        let blurred = blur_line(&line, radius);
        // Write the column back in place
        for (cell, value) in cells.iter_mut().skip(column).step_by(columns).zip(blurred) {
            *cell = value;
        }
    }
}

/// `line` averaged over a window `radius` cells wide each way, cells past the ends counting as empty.
fn blur_line(line: &[f32], radius: usize) -> Vec<f32> {
    let span = f32_of(u32::try_from(2 * radius + 1).unwrap_or(1));
    let mut prefix = Vec::with_capacity(line.len() + 1);
    prefix.push(0.0_f32);
    // Sum the cells up to each point
    for value in line {
        prefix.push(prefix.last().copied().unwrap_or(0.0) + value);
    }
    let sum_to = |index: usize| prefix.get(index.min(line.len())).copied().unwrap_or(0.0);
    (0..line.len())
        .map(|index| (sum_to(index + radius + 1) - sum_to(index.saturating_sub(radius))) / span)
        .collect()
}

/// Lays `colour` at `alpha` over `pixel`, as source-over compositing does.
fn blend(pixel: &mut [u8], colour: [u8; 3], alpha: f32) {
    // Leave uncovered pixels as they are
    if alpha <= 0.0 {
        return;
    }
    let below = f32::from(pixel.get(3).copied().unwrap_or(0)) / 255.0;
    let out = alpha + below * (1.0 - alpha);
    // Mix each colour channel, weighted by both alphas
    for (channel, source) in pixel.iter_mut().zip(colour) {
        let mixed = (f32::from(source) * alpha + f32::from(*channel) * below * (1.0 - alpha)) / out;
        *channel = byte(mixed);
    }
    // Set the combined alpha
    if let Some(a) = pixel.get_mut(3) {
        *a = byte(out * 255.0);
    }
}

/// One segment of an outline, in image pixels with y pointing down.
#[derive(Debug, Clone, Copy)]
enum Curve {
    Line(Point, Point),
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
}

/// Closed outlines to fill.
#[derive(Debug, Default)]
struct Shape(Vec<Curve>);

impl Shape {
    /// The smallest box holding every point, as (left, top, right, bottom).
    fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        // Take every point of each segment
        let points = self.0.iter().flat_map(|curve| match *curve {
            Curve::Line(a, b) => vec![a, b],
            Curve::Quad(a, b, c) => vec![a, b, c],
            Curve::Cubic(a, b, c, d) => vec![a, b, c, d],
        });
        points.fold(None, |bounds, p| {
            Some(bounds.map_or(
                (p.x, p.y, p.x, p.y),
                |(l, t, r, b): (f32, f32, f32, f32)| {
                    (l.min(p.x), t.min(p.y), r.max(p.x), b.max(p.y))
                },
            ))
        })
    }

    /// Moves every outline by (`dx`, `dy`).
    fn translate(&mut self, dx: f32, dy: f32) {
        let shift = |p: &mut Point| *p = point(p.x + dx, p.y + dy);
        // Shift every outline
        for curve in &mut self.0 {
            // Reach each point whatever the segment's kind
            match curve {
                Curve::Line(a, b) => [a, b].into_iter().for_each(shift),
                Curve::Quad(a, b, c) => [a, b, c].into_iter().for_each(shift),
                Curve::Cubic(a, b, c, d) => [a, b, c, d].into_iter().for_each(shift),
            }
        }
    }
}

/// A `width`×`height` rectangle at the image's top-left corner, its corners rounded by `radius`.
fn rectangle(width: f32, height: f32, radius: f32) -> Shape {
    // Trace in font coordinates, y up from the image's bottom edge
    let mut path = Path2d {
        origin: (0.0, height),
        ..Path2d::default()
    };
    // Set a cubic's handles at the fraction of the radius that traces a quarter circle
    let k = radius * 0.552_284_8;
    let (w, h, r) = (width, height, radius);
    path.move_to(r, 0.0);
    path.line_to(w - r, 0.0);
    path.curve_to(w - r + k, 0.0, w, r - k, w, r);
    path.line_to(w, h - r);
    path.curve_to(w, h - r + k, w - r + k, h, w - r, h);
    path.line_to(r, h);
    path.curve_to(r - k, h, 0.0, h - r + k, 0.0, h - r);
    path.line_to(0.0, r);
    path.curve_to(0.0, r - k, r - k, 0.0, r, 0.0);
    path.close();
    path.shape
}

/// Collects closed outlines given in font coordinates (y up) from `origin`, a point in the image (y down).
#[derive(Debug, Default)]
struct Path2d {
    shape: Shape,
    origin: (f32, f32),
    start: Option<Point>,
    at: Point,
}

impl Path2d {
    fn place(&self, x: f32, y: f32) -> Point {
        point(self.origin.0 + x, self.origin.1 - y)
    }
}

impl PathSink for Path2d {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.at = self.place(x, y);
        self.start = Some(self.at);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.place(x, y);
        self.shape.0.push(Curve::Line(self.at, to));
        self.at = to;
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (control, to) = (self.place(cx0, cy0), self.place(x, y));
        self.shape.0.push(Curve::Quad(self.at, control, to));
        self.at = to;
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (c0, c1, to) = (self.place(cx0, cy0), self.place(cx1, cy1), self.place(x, y));
        self.shape.0.push(Curve::Cubic(self.at, c0, c1, to));
        self.at = to;
    }

    fn close(&mut self) {
        // Close the open outline back to its start
        if let Some(start) = self.start.take() {
            // Add the closing segment when the pen lies away from the start
            if start != self.at {
                self.shape.0.push(Curve::Line(self.at, start));
            }
            self.at = start;
        }
    }
}

/// One glyph placed on the line: its font, size, id and pen position, in pixels from the line's start.
struct Placed {
    font: &'static Font,
    size: f32,
    glyph: GlyphId,
    x: f32,
    /// How far above the baseline it sits, in pixels. Icons are lifted onto the text's middle.
    rise: f32,
}

/// The text font's measures at one size, in pixels.
struct TextMetrics {
    /// The height of a capital letter.
    cap: f32,
}

impl TextMetrics {
    fn at(size: f32) -> Result<Self, Error> {
        let text = ScalerFont::unhinted(fonts()?.text.clone(), Some(size));
        let cap = text.metrics().cap_height().unwrap_or(size * 0.7);
        Ok(Self { cap })
    }
}

/// A shaped line of runs at one text size.
struct Line {
    placed: Vec<Placed>,
    /// The line's width in pixels.
    advance: f32,
}

impl Line {
    /// Shapes `runs`: text in Inter with its kerning, icons from Lucide lifted onto the middle of a capital.
    fn shape(runs: &[Run], size: f32) -> Result<Self, Error> {
        let fonts = fonts()?;
        let cap = TextMetrics::at(size)?.cap;
        let mut line = Self {
            placed: Vec::new(),
            advance: 0.0,
        };
        // Lay out each run after the one before
        for run in runs {
            // Place each run by its kind
            match run {
                Run::Text(text) => {
                    line.advance += line.push(&fonts.text, size, text, line.advance, 0.0)?;
                }
                Run::Icon(icon) => {
                    let icons = ScalerFont::unhinted(fonts.icons.clone(), Some(size));
                    let rise = icon_bounds(&icons, &fonts.icons, *icon)
                        .map_or(0.0, |(low, high)| cap / 2.0 - f32::midpoint(low, high));
                    let content = icon.codepoint().to_string();
                    line.advance += line.push(&fonts.icons, size, &content, line.advance, rise)?;
                }
            }
        }
        Ok(line)
    }

    /// Places `content` shaped in `font` at `size` from `x`, `rise` above the baseline, and returns its width.
    fn push(
        &mut self,
        font: &'static Font,
        size: f32,
        content: &str,
        x: f32,
        rise: f32,
    ) -> Result<f32, Error> {
        let scale = size / f32::from(font.units_per_em().max(1));
        let mut buffer = Buffer::new();
        buffer.push_str(content);
        buffer.set_direction(Direction::LeftToRight);
        buffer.guess_segment_properties();
        harfrust::shape(&ShaperFont::new(font), &mut buffer, ShapeOptions::new())
            .map_err(|e| Error::Shape(format!("{e:?}")))?;
        let mut pen = 0.0;
        // Place each shaped glyph and move the pen past it
        for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            self.placed.push(Placed {
                font,
                size,
                glyph: GlyphId::new(info.glyph_id),
                x: x + pen + units(position.x_offset) * scale,
                rise: rise + units(position.y_offset) * scale,
            });
            pen += units(position.x_advance) * scale;
        }
        Ok(pen)
    }

    /// The outlines of the line's glyphs, starting at `x` on a baseline at `baseline`, in image pixels.
    fn glyphs(&self, x: f32, baseline: f32) -> Result<Shape, Error> {
        let mut path = Path2d::default();
        // Draw each glyph at its place
        for glyph in &self.placed {
            let scaler = ScalerFont::unhinted(glyph.font.clone(), Some(glyph.size));
            path.origin = (x + glyph.x, baseline - glyph.rise);
            // Draw the glyphs that have an outline
            if let Some(outline) = scaler.outline(glyph.glyph) {
                outline
                    .draw(DrawMemory::Scratch, &mut path)
                    .map_err(|e| Error::Shape(format!("{e:?}")))?;
            }
        }
        path.close();
        Ok(path.shape)
    }
}

/// The lowest and highest point of `icon` drawn by `scaler`, in pixels above the baseline.
fn icon_bounds(scaler: &ScalerFont, font: &Font, icon: Icon) -> Option<(f32, f32)> {
    let glyph = font.charmap().map_unicode(icon.codepoint())?;
    let mut bounds = ControlBoundsSink::new();
    scaler
        .outline(glyph)?
        .draw(DrawMemory::Scratch, &mut bounds)
        .ok()?;
    bounds.bounding_box().map(|b| (b.y_min, b.y_max))
}

/// Font units as a float. Shaping positions stay far within f32's exact range.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "glyph positions are small integers"
)]
fn units(value: i32) -> f32 {
    value as f32
}

/// Pixels as a float.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "image sizes are small integers"
)]
fn f32_of(value: u32) -> f32 {
    value as f32
}

/// A whole pixel coordinate of zero or more, already rounded.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "callers pass floored or ceiled coordinates within the image"
)]
fn whole(value: f32) -> u32 {
    value.max(0.0) as u32
}

/// A channel value from 0 to 255, rounded.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to a byte's range first"
)]
fn byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// A screen coordinate as a float. Coordinates stay far within f32's exact range.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "screen coordinates are small integers"
)]
fn signed<T: Into<i64>>(value: T) -> f32 {
    value.into() as f32
}

/// A size as an index into pixel rows.
fn as_index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::CAPTION;

    /// A fully opaque row of `parts` at `size` pixels per em, centred on (`x`, `y`).
    fn row(parts: Vec<Part>, size: u16, x: i32, y: i32) -> Row {
        Row {
            parts,
            centre: (x, y),
            size: size * 10,
            alpha: 255,
        }
    }

    /// The opacity of the paint at the point.
    fn alpha(image: &Image, x: u32, y: u32) -> u8 {
        image.rgba[as_index((y * image.width + x) * 4 + 3)]
    }

    /// The mask's level at the point.
    fn level(mask: &Mask, x: u32, y: u32) -> u8 {
        mask.luma[as_index(y * mask.width + x)]
    }

    /// The columns between `from` and `to` whose mask is lit in row `y`, as (first, last).
    fn lit(mask: &Mask, from: u32, to: u32, y: u32) -> Option<(u32, u32)> {
        let columns: Vec<u32> = (from..to).filter(|&x| level(mask, x, y) > 128).collect();
        Some((*columns.first()?, *columns.last()?))
    }

    /// The layers of a row of two keycaps at the screen's centre, with the row's measured width.
    fn two_keycaps() -> (Layers, f32) {
        let parts = vec![Part::Key("⌘".into()), Part::Key("V".into())];
        let width = row_width(&parts, 30.0).unwrap();
        let layers = draw(&Look {
            focus: 0,
            rows: vec![row(parts, 30, 960, 540)],
        })
        .unwrap();
        (layers, width)
    }

    /// The layers of a look in full focus with an empty list of rows.
    fn focused() -> Layers {
        draw(&Look {
            focus: 255,
            rows: Vec::new(),
        })
        .unwrap()
    }

    // The gap is the size of the screen.
    #[test]
    fn the_gap_has_the_screen_size() {
        let image = gap();

        assert_eq!((image.width, image.height), SCREEN);
    }

    // The gap is fully transparent.
    #[test]
    fn the_gap_is_clear() {
        let image = gap();

        assert!(image.rgba.iter().all(|&b| b == 0));
    }

    // An empty look draws a clear paint and a closed mask.
    #[test]
    fn an_empty_look_draws_clear_layers() {
        let clear = draw(&Look::default()).unwrap();

        assert!(clear.paint.rgba.iter().all(|&b| b == 0));
        assert!(clear.mask.luma.iter().all(|&l| l == 0));
    }

    // Focus dims the whole paint.
    #[test]
    fn focus_dims_the_paint() {
        let focused = focused();

        assert_eq!(alpha(&focused.paint, 10, 10), byte(DIM * 255.0));
    }

    // Focus lets the blurred footage through the whole mask.
    #[test]
    fn focus_opens_the_mask() {
        let focused = focused();

        assert!(focused.mask.luma.iter().all(|&l| l == 255));
    }

    // A row spans its measured width, centred on its point.
    #[test]
    fn a_row_spans_its_width_around_its_centre() {
        let (layers, width) = two_keycaps();

        let (first, last) = lit(&layers.mask, 0, 1920, 540).unwrap();

        assert!(
            u32::midpoint(first, last).abs_diff(960) <= 1,
            "{first}..{last}"
        );
        assert!(
            (f32_of(last - first) - width).abs() <= 2.0,
            "{first}..{last} for {width}"
        );
    }

    // A row lays one platter per part, with a clear gap between them.
    #[test]
    fn a_row_lays_a_platter_per_part() {
        let (layers, _) = two_keycaps();

        let (first, last) = lit(&layers.mask, 0, 1920, 540).unwrap();

        assert!((first..=last).any(|x| level(&layers.mask, x, 540) == 0));
    }

    // A row lets the material through the mask on its own height alone.
    #[test]
    fn a_row_opens_the_mask_on_its_own_height() {
        let (layers, _) = two_keycaps();

        let above = level(&layers.mask, 960, 400);

        assert_eq!(above, 0, "nothing above the row");
    }

    // A row paints its platters.
    #[test]
    fn a_row_paints_its_platters() {
        let (layers, _) = two_keycaps();

        let (first, _) = lit(&layers.mask, 0, 1920, 540).unwrap();

        assert!(alpha(&layers.paint, first + 10, 540) > 0);
    }

    // Platters share one height, for a keycap and an icon alike.
    #[test]
    fn platters_share_a_height() {
        let short = row_width(&[Part::Key("a".into())], 30.0).unwrap();
        let icon = row_width(&[Part::Icon(Icon::FastForward)], 30.0).unwrap();

        assert!((short - PLATTER_HEIGHT * 30.0).abs() < 0.01, "{short}");
        assert!((icon - PLATTER_HEIGHT * 30.0).abs() < 0.01, "{icon}");
    }

    // A word's platter grows with the word.
    #[test]
    fn platters_fit_their_words() {
        let short = row_width(&[Part::Key("a".into())], 30.0).unwrap();
        let long = row_width(&[Part::Label(CAPTION.into())], 30.0).unwrap();

        assert!(long > short * 3.0, "{long}");
    }

    // Text too wide for the screen ends within it.
    #[test]
    fn text_too_wide_ends_within_the_screen() {
        let width = row_width(&[Part::Label("word ".repeat(200))], 30.0).unwrap();

        assert!(width <= f32_of(SCREEN.0), "{width}");
    }

    // Shortening cuts the longest text by a character and ends it in an ellipsis.
    #[test]
    fn shortening_ends_the_longest_text_in_an_ellipsis() {
        let mut runs = vec![Run::Text("ab".into())];

        let cut = shorten_longest_text(&mut runs);

        assert!(cut);
        assert_eq!(runs, [Run::Text("a…".into())]);
    }

    // Shortening reports false once the text is as short as it gets.
    #[test]
    fn shortening_stops_at_the_shortest_text() {
        let mut runs = vec![Run::Text("a…".into())];

        let cut = shorten_longest_text(&mut runs);

        assert!(!cut);
    }

    // A platter's corners curve continuously: the shape keeps more of its corner than a circular arc does.
    #[test]
    fn corners_curve_continuously() {
        let mut squircle_cover = 0.0;
        let mut circle_cover = 0.0;

        rasterize(&squircle(100.0, 100.0, 50.0), 100, 100, |x, y, c| {
            // Sum the top-left corner's coverage
            if x < 20 && y < 20 {
                squircle_cover += c;
            }
        });
        rasterize(&rectangle(100.0, 100.0, 50.0), 100, 100, |x, y, c| {
            // Sum the top-left corner's coverage
            if x < 20 && y < 20 {
                circle_cover += c;
            }
        });

        assert!(
            squircle_cover > circle_cover,
            "{squircle_cover} against {circle_cover}"
        );
    }

    // Kerning pulls the letters of a pair closer together.
    #[test]
    fn kerning_pulls_pairs_together() {
        let width = |s: &str| Line::shape(&[Run::Text(s.into())], 100.0).unwrap().advance;

        let pair = width("AV");
        let apart = width("A") + width("V");

        assert!(pair < apart - 1.0);
    }

    // The icons come from the Lucide font.
    #[test]
    fn icons_come_from_lucide() {
        let fonts = fonts().unwrap();

        // Check every icon an effect shows
        for icon in [Icon::FastForward, Icon::ZoomIn] {
            let glyph = fonts.icons.charmap().map_unicode(icon.codepoint());

            assert!(glyph.is_some(), "{icon:?}");
        }
    }

    // Each icon shows with a width.
    #[test]
    fn icons_show_with_a_width() {
        // Measure every icon an effect shows
        for icon in [Icon::FastForward, Icon::ZoomIn] {
            let width = Line::shape(&[Run::Icon(icon)], 22.0).unwrap().advance;

            assert!(width > 14.0, "{icon:?} is {width} wide");
        }
    }

    // A paint and a mask written as PNG read back with their size.
    #[test]
    fn pngs_round_trip() {
        let layers = draw(&Look::default()).unwrap();
        let dir = std::env::temp_dir();
        let paint = dir.join(format!("taperec-paint-{}.png", std::process::id()));
        let mask = dir.join(format!("taperec-mask-{}.png", std::process::id()));

        write_png(&layers.paint, &paint).unwrap();
        write_mask(&layers.mask, &mask).unwrap();

        // Read each image's size back
        for path in [&paint, &mask] {
            let decoder = png::Decoder::new(std::io::BufReader::new(File::open(path).unwrap()));
            let reader = decoder.read_info().unwrap();
            assert_eq!((reader.info().width, reader.info().height), SCREEN);
            let _ = std::fs::remove_file(path);
        }
    }
}
