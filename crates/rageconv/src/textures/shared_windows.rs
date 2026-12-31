//! Stand-in for the shared window picture of GTA V.
//!
//! Many cars use `vehicle_generic_glasswindows2` for their windows and do not ship it. Their texture coordinates pick a
//! place on it: a clear pane with its dark border, or dark privacy glass. The picture of GTA VI has other places, so
//! such windows came out grey or half covered. This one is drawn from plain shapes at the places that cars expect.
use super::formats::{max_mips, mip_dims};
use super::glass_picture::RGBA8_UNORM;
use crate::ir::Texture;

type Point = [f32; 2];
type Colour = [u8; 4];

pub(crate) const NAME: &str = "vehicle_generic_glasswindows2";
/// Clear glass, slightly green.
pub(super) const CLEAR: Colour = [10, 26, 21, 43];
const BORDER: Colour = [5, 5, 5, 214];
const PRIVACY: Colour = [5, 5, 5, 204];
const HEATING: Colour = [0, 0, 0, 189];

const SIDE: usize = 512;
/// The places below are in units of 1/1024 of the picture.
const UNITS: f32 = 1024.;
/// Lines per pixel row at which the edge of a shape is measured.
const LINES: usize = 4;
/// Straight pieces of a curved edge.
const PIECES: usize = 12;

/// Where the rear window changes from clear to privacy glass.
const MIDDLE: f32 = 520.;
/// Top edges of the heating wires in the clear half of the rear window, and their thickness.
const WIRES: [f32; 15] = [482., 500., 520., 542., 564., 584., 604., 624., 644., 664., 684., 704., 722., 742., 762.];
const WIRE: f32 = 2.;

/// The curve from `a` to `b` whose middle is `via`.
fn curve(a: Point, via: Point, b: Point) -> impl Iterator<Item = Point> {
    (0..=PIECES).map(move |i| {
        let t = i as f32 / PIECES as f32;
        let (from, middle, to) = ((1. - t) * (1. - 2. * t), 4. * t * (1. - t), t * (2. * t - 1.));
        [0, 1].map(|k| from * a[k] + middle * via[k] + to * b[k])
    })
}

fn rectangle([x0, y0]: Point, [x1, y1]: Point) -> Vec<Point> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Outlines and colours in the order in which they cover each other.
fn shapes() -> Vec<(Vec<Point>, Colour)> {
    let windscreen =
        curve([31., 66.], [500., 20.], [961., 66.]).chain(curve([848., 386.], [500., 360.], [143., 386.])).collect();
    let rear =
        curve([42., 811.], [66., 625.], [122., 452.]).chain(curve([894., 452.], [950., 625.], [975., 811.])).collect();
    let rear_clear = curve([42., 811.], [66., 625.], [122., 452.]).chain([[MIDDLE, 452.], [MIDDLE, 811.]]).collect();
    let quarter = curve([570., 903.], [796., 930.], [972., 992.]).chain([[972., 1004.], [544., 1012.]]).collect();
    let mut shapes = vec![
        (windscreen, CLEAR),
        (rectangle([927., 322.], [1024., 411.]), PRIVACY),
        (rear, PRIVACY),
        (rear_clear, CLEAR),
        (vec![[48., 857.], [237., 857.], [243., 978.]], CLEAR),
        (vec![[36., 889.], [85., 915.], [138., 950.], [178., 980.], [190., 1001.], [86., 1003.]], CLEAR),
        (vec![[264., 871.], [490., 871.], [490., 1008.], [270., 1011.]], CLEAR),
        (quarter, CLEAR),
        (rectangle([869., 828.], [995., 928.]), CLEAR),
    ];
    // The wires start a little inside of the slanted edge of the window.
    shapes.extend(WIRES.map(|y| (rectangle([110. - (y - 470.) / 5., y], [MIDDLE, y + WIRE]), HEATING)));
    shapes
}

/// How much of every pixel lies inside of an outline.
fn coverage(outline: &[Point]) -> Vec<f32> {
    let scale = SIDE as f32 / UNITS;
    let mut out = vec![0.; SIDE * SIDE];
    for (row, pixels) in out.chunks_exact_mut(SIDE).enumerate() {
        for line in 0..LINES {
            let y = (row as f32 + (line as f32 + 0.5) / LINES as f32) / scale;
            let edges = outline.iter().zip(outline.iter().cycle().skip(1));
            let mut crossings: Vec<f32> = edges
                .filter(|(a, b)| (a[1] <= y) != (b[1] <= y))
                .map(|(a, b)| scale * (a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])))
                .collect();
            crossings.sort_unstable_by(f32::total_cmp);
            for span in crossings.chunks_exact(2) {
                let end = (span[1].ceil() as usize).min(SIDE);
                for (x, pixel) in pixels.iter_mut().enumerate().take(end).skip(span[0] as usize) {
                    *pixel += (span[1].min(x as f32 + 1.) - span[0].max(x as f32)) / LINES as f32;
                }
            }
        }
    }
    out
}

/// The next smaller size of a picture: the average of four pixels each.
fn halved(pixels: &[Colour], side: usize) -> Vec<Colour> {
    let half = side / 2;
    let average = |i: usize| {
        let first = 2 * (i / half * side + i % half);
        let four = [first, first + 1, first + side, first + side + 1].map(|p| pixels[p]);
        std::array::from_fn(|k| (four.iter().map(|p| u16::from(p[k])).sum::<u16>().div_ceil(4)) as u8)
    };
    (0..half * half).map(average).collect()
}

pub(crate) fn picture() -> Texture {
    let mut pixels = vec![BORDER; SIDE * SIDE];
    for (outline, colour) in shapes() {
        for (pixel, share) in pixels.iter_mut().zip(coverage(&outline)) {
            let mix = |k: usize| f32::from(pixel[k]) + share * (f32::from(colour[k]) - f32::from(pixel[k]));
            *pixel = std::array::from_fn(|k| mix(k).round() as u8);
        }
    }
    let side = SIDE as i64;
    let mut mips = vec![pixels.concat()];
    for level in 1..max_mips(side, side) as u32 {
        pixels = halved(&pixels, mip_dims(side, side, level - 1).0 as usize);
        mips.push(pixels.concat());
    }
    Texture {
        name: Some(NAME.into()),
        width: side,
        height: side,
        mip_count: mips.len() as i64,
        dxgi_format: RGBA8_UNORM,
        depth: 1,
        dimension: 2,
        mips: mips.into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_find_their_places() {
        let picture = picture();
        let at = |u: f32, v: f32| {
            let [x, y] = [u, v].map(|t| (t * SIDE as f32) as usize);
            <[u8; 4]>::try_from(&picture.mips[0][4 * (y * SIDE + x)..][..4]).unwrap()
        };
        // Windscreen, left half of the rear window and the small panes.
        for (u, v) in [
            (0.5, 0.2),
            (0.06, 0.09),
            (0.9, 0.09),
            (0.3, 0.46),
            (0.1, 0.77),
            (0.2, 0.87),
            (0.09, 0.94),
            (0.36, 0.92),
            (0.7, 0.94),
            (0.91, 0.86),
        ] {
            assert_eq!(at(u, v), CLEAR, "{u} {v}");
        }
        for (u, v) in [(0.54, 0.45), (0.9, 0.75), (0.95, 0.36)] {
            assert_eq!(at(u, v), PRIVACY, "{u} {v}");
        }
        for (u, v) in [(0., 0.), (0.5, 0.4), (0.05, 0.3), (0.95, 0.3), (0.51, 0.86), (0.99, 0.99)] {
            assert_eq!(at(u, v), BORDER, "{u} {v}");
        }
        assert_eq!(at(0.3, (WIRES[3] + 0.5) / UNITS), HEATING);
    }

    #[test]
    fn small_sizes_are_averages() {
        let picture = picture();
        let sizes: Vec<_> = picture.mips.iter().map(|m| m.len() / 4).collect();
        assert_eq!(sizes, (0..=9).rev().map(|i| 1 << (2 * i)).collect::<Vec<_>>());
        let mean =
            |mip: &[u8]| mip.iter().skip(3).step_by(4).map(|&a| f32::from(a)).sum::<f32>() / (mip.len() / 4) as f32;
        assert!((mean(&picture.mips[0]) - mean(&picture.mips[5])).abs() < 3.);
        assert_eq!(halved(&[[0; 4], [10; 4], [20; 4], [30; 4]], 2), [[15; 4]]);
    }
}
