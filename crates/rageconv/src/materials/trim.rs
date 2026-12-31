//! Empirical V vehicle_mesh -> VI standard_vehicle response, fitted to
//! paired overcast booth grids on flat, opaque trim with white vertex RGBA.
//! Measurements are relative to the black-base, white-specular control.
//! These are swatch fits, not a channel transform for arbitrary image maps.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrimSwatch {
    pub diffuse: [u8; 3], // sRGB
    pub finish: [u8; 4],  // linear
}

// Relative reflection by V specular G, R, B (uniform axes, endpoints included).
const RESPONSE: [[[f64; 4]; 4]; 3] = [
    [
        [0., 0., 0., 0.],
        [0.050173616, 0.124090076, 0.171117965, 0.212829373],
        [0.251277316, 0.361763007, 0.440614400, 0.505567453],
        [0.597394385, 0.666640784, 0.711951605, 0.747218678],
    ],
    [
        [0., 0., 0., 0.],
        [0.009828176, 0.178926293, 0.267053925, 0.337882015],
        [0.038573988, 0.405164359, 0.573690351, 0.689027887],
        [0.105754912, 0.620752426, 0.817861856, 0.939759998],
    ],
    [
        [0., 0., 0., 0.],
        [0.003681945, 0.209252799, 0.312249705, 0.391607701],
        [0.004122113, 0.456626761, 0.637457448, 0.758458267],
        [0.009040929, 0.675608941, 0.880056564, 1.],
    ],
];
// V gloss -> VI roughness byte. The other two ramps measure VI reflection
// versus smoothness at white, and versus diffuse grey at maximum smoothness.
const ROUGHNESS: [f64; 16] = [
    51., 51., 51., 51., 51., 51., 47., 45., 42., 37., 35., 27., 18., 18., 18., 0.,
];
const EFFICIENCY: [f64; 16] = [
    1.397620320,
    1.393201537,
    1.380459159,
    1.371122152,
    1.363274289,
    1.353029321,
    1.335022445,
    1.318056398,
    1.308035074,
    1.296868983,
    1.203283600,
    1.154173550,
    1.111812450,
    1.078807080,
    1.044401126,
    1.,
];
const GREY: [f64; 16] = [
    0.,
    0.045587629,
    0.119676346,
    0.213203017,
    0.309796316,
    0.397677988,
    0.470493846,
    0.547528434,
    0.634933079,
    0.705864335,
    0.774770966,
    0.807216954,
    0.848855990,
    0.902294076,
    0.954087575,
    1.,
];

// Darkest base with its own booth grid. Anything below is interpolated.
const FITTED_BASE: f64 = 115.;

fn sample(values: &[f64], x: f64) -> f64 {
    let pos = x * (values.len() - 1) as f64;
    let i = (pos as usize).min(values.len() - 2);
    values[i] + (values[i + 1] - values[i]) * (pos - i as f64)
}

pub(super) fn translate(base: [u8; 3], spec: [u8; 3]) -> TrimSwatch {
    let [r, g, b] = spec.map(|v| f64::from(v) / 255.);
    let planes = RESPONSE.map(|rows| sample(&rows.map(|row| sample(&row, b)), r));
    let strength = sample(&planes, g);
    let rough = sample(&ROUGHNESS, g).round() as u8;
    let response = strength / sample(&EFFICIENCY, 1. - f64::from(rough) / 255.);
    // Invert the measured grey ramp (steps of 17 sRGB bytes).
    let high = GREY
        .partition_point(|&x| x < response)
        .clamp(1, GREY.len() - 1);
    let low = high - 1;
    let fraction = (response - GREY[low]) / (GREY[high] - GREY[low]);
    let lift = ((low as f64 + fraction) * 17.).round();
    // Fit from the grey and red controls. Combine pigment with the neutral
    // reflection and scale all channels together to retain the tint.
    let gain = 0.74 - 0.16 * (strength * 5.).min(1.);
    let rgb = base.map(|v| (f64::from(v) * gain).hypot(lift));
    let peak = rgb.into_iter().fold(255., f64::max);

    // The black control is all reflection. The grey and red controls also show
    // pigment, which needs a rougher, less metallic finish on weak speculars.
    // Move between them by the pigment's share of the result, so a base of 1
    // looks like 0. Bases as bright as the grey control keep the fitted finish.
    let share = |v: f64| {
        let pigment = (v * gain).powi(2);
        if pigment > 0. { pigment / (pigment + lift * lift) } else { 0. }
    };
    let brightest = f64::from(base.into_iter().max().unwrap_or(0));
    let coloured = (share(brightest) / share(FITTED_BASE)).min(1.);
    let mix = |black: f64, fitted: f64| (black + (fitted - black) * coloured).round() as u8;
    let intensity = 255. * (strength * 3.).min(1.);
    let floor = 255. * (1. - (strength * 2.).min(1.)).powi(2);
    let rough = f64::from(rough);
    TrimSwatch {
        diffuse: rgb.map(|v| (255. * v / peak).round() as u8),
        finish: [mix(255., intensity), mix(rough, rough.max(floor)), 255, 255],
    }
}

#[test]
fn paired_booth_controls() {
    for (base, spec, diffuse, finish) in [
        ([0; 3], [255; 3], [255; 3], [255, 0, 255, 255]),
        ([0; 3], [115; 3], [60; 3], [255, 45, 255, 255]),
        ([0; 3], [90, 205, 33], [25; 3], [255, 18, 255, 255]),
        ([115; 3], [115; 3], [90; 3], [224, 45, 255, 255]),
        (
            [224, 32, 24],
            [57, 125, 33],
            [158, 28, 24],
            [39, 206, 255, 255],
        ),
        ([224, 32, 24], [255; 3], [255, 228, 228], [255, 0, 255, 255]),
        ([224, 32, 24], [0; 3], [166, 24, 18], [0, 255, 255, 255]),
    ] {
        assert_eq!(translate(base, spec), TrimSwatch { diffuse, finish });
    }
}

#[test]
fn near_black_keeps_the_black_reflection() {
    // Carbon, weak grey and stronger grey speculars.
    for spec in [[90, 205, 33], [57, 125, 33], [66; 3], [115; 3], [255; 3]] {
        let black = translate([0; 3], spec);
        let near = translate([1; 3], spec);
        for (a, b) in black.diffuse.iter().chain(&black.finish).zip(near.diffuse.iter().chain(&near.finish)) {
            assert!(a.abs_diff(*b) <= 2, "{spec:?}: {black:?} {near:?}");
        }
        // Lighter bases move steadily towards the fitted finish, without a jump.
        let mut last = black;
        for v in 1..=255 {
            let next = translate([v; 3], spec);
            assert!(next.diffuse[0] >= last.diffuse[0] && next.finish[1] >= last.finish[1], "{spec:?} {v}");
            assert!(next.finish[0] <= last.finish[0], "{spec:?} {v}");
            assert!(next.finish[1] - last.finish[1] <= 12, "{spec:?} {v}");
            last = next;
        }
    }
    // Glossy black plastic is often authored slightly above black.
    let trim = translate([12; 3], [90, 205, 33]);
    assert!(trim.finish[1] < 50 && trim.finish[0] > 220, "{trim:?}");
}
