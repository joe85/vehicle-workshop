//! Serialize only numeric scene data and generated identifiers. Imported file
//! names must never become executable paths or XML includes.
use super::*;
use std::{
    io::{BufReader, BufWriter, Write},
    process::{Command, ExitStatus, Stdio},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn xyz([x, y, z]: Point) -> String {
    format!("{x} {y} {z}")
}
fn linear(rgb: Point) -> Point {
    rgb.map(|x| {
        let x = x / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}
fn unit(v: Point) -> Point {
    let l = dot(v, v).sqrt().max(1e-7);
    v.map(|x| x / l)
}
fn cross([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn matrix(p: Point, x: Point, y: Point, z: Point) -> String {
    format!("{} 0 {} 0 {} 0 {} 1", xyz(x), xyz(y), xyz(z), xyz(p))
}
fn connect(w: &mut impl Write, from: &str, to: &str) -> Result<()> {
    writeln!(w, r#"<connect from="{from}" to="{to}"/>"#)?;
    Ok(())
}
fn png_rgba(path: &Path, w: usize, h: usize, data: &[u8]) -> Result<()> {
    let mut enc = png::Encoder::new(BufWriter::new(fs::File::create(path)?), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_compression(png::Compression::Fast);
    enc.write_header()?.write_image_data(data)?;
    Ok(())
}
fn surface(
    w: &mut impl Write,
    dir: &Path,
    i: usize,
    m: &Material,
    s: &Shader,
    air: bool,
    assets: &HashMap<String, Texture>,
    dirt: f32,
) -> Result<()> {
    let name = s.name.as_deref().unwrap_or("");
    let lantern = name.contains("glass") && !m.glass;
    let param = |key: &str| s.params.iter().find(|p| p.name.as_deref() == Some(key));
    let map = |sampler: &str| -> Option<&Texture> {
        if name == "vehicle_mesh" {
            let texture = rageconv::materials::mapping::mesh_texture(s, sampler)?;
            return assets.get(&texture.to_lowercase());
        }
        assets.get(&param(sampler)?.value.get("name")?.as_str()?.to_lowercase())
    };
    let packed = |key: &str, role: &str| -> Result<bool> {
        let Some(t) = map(key) else { return Ok(false) };
        let (width, height) = (t.width as usize, t.height as usize);
        if width == 0 || height == 0 || width.max(height) > 8192 {
            return Ok(false);
        }
        let Some(bytes) = t.mips.first() else {
            return Ok(false);
        };
        let Ok(mut image) = decode_rgba(bytes, width, height, t.dxgi_format) else {
            return Ok(false);
        };
        for px in image.data.chunks_exact_mut(4) {
            if role == "bump" {
                px[1] = 255 - px[1]
            }
            px[3] = 255;
        }
        png_rgba(
            &dir.join(format!("{role}{i}.png")),
            width,
            height,
            &image.data,
        )?;
        Ok(true)
    };
    let detail = m.tex.is_some() && matches!(name, "vehicle_mesh" | "vehicle_tire");
    let bump = detail && packed("BumpSampler", "bump")?;
    // The diffuse and specular samplers are independent. A missing
    // shared base colour must not turn a supplied finish matte.
    let spec = m.trim_metal.is_none() && (detail || (name == "vehicle_mesh" && m.gloss != 1.))
        && packed("SpecSampler", "spec")?;
    let metallic = m.body_atlas && packed("SpecSampler", "metal")?;
    let matte = name == "vehicle_mesh" && m.gloss == 0. && !spec && m.trim_metal.is_none();
    let (metal, rough, coat) = if m.mirror {
        (1., 0.035, 0.)
    } else if let Some(metal) = m.trim_metal {
        (metal, 1. - m.gloss, 0.)
    } else if matte {
        (0., 0.95, 0.)
    } else if m.glass {
        (0.3, 0.075, 0.45)
    } else if m.body_atlas {
        (0.35, 0.22, 0.55)
    } else if m.paint && air {
        (0.14, 0.52, 0.08)
    } else if let Some(pearl) = m.pearl {
        (0., pearl.roughness, 1.)
    } else if m.paint {
        (if m.tex.is_some() { 0.14 } else { 0.56 }, 0.235, 0.9)
    } else if m.gloss == 1. {
        (0.98, 0.16, 0.)
    } else if m.tire && m.gloss > 0.12 && !spec {
        (0., 0.10, 0.)
    } else if m.tire || name.contains("mesh") {
        (0.04, 0.64, 0.)
    } else {
        (0.18, 0.42, 0.)
    };
    let metal = if spec { 0. } else { metal };
    let alpha = if m.inner {
        0.055
    } else if m.glass {
        0.17
    } else {
        1.
    };
    let color = xyz(if m.mirror || m.trim_metal.is_some() {
        linear(m.color)
    } else if m.glass {
        [0.12, 0.15, 0.18]
    } else if m.gloss == 1. {
        [0.66, 0.68, 0.7]
    } else {
        linear(m.color)
    });
    let glow = if lantern {
        2.4
    } else if m.lit && m.tex.is_some() {
        1.4
    } else {
        0.
    };
    // Approximate cool sky reflections on glossy bodywork in the indoor studio.
    let pearl_params;
    let reflection = if let Some(pearl) = m.pearl {
        // Tint the reflective lobe, leaving the black/dark pigment and
        // the sharp neutral clear coat independent of the pearl.
        let tint = xyz(linear(pearl.colour.map(f32::from)));
        let f = pearl.reflectivity.min(0.9);
        let ior = (1. + f) / (1. - f);
        pearl_params = format!(r#"specular_tint="{tint}" ior="{ior}" coat_roughness="0.045" coat_ior="1.65""#);
        &pearl_params
    } else if m.tire && m.gloss > 0.12 && !spec {
        let f = m.gloss.sqrt().min(0.9);
        pearl_params = format!(r#"ior="{}""#, (1. + f) / (1. - f));
        &pearl_params
    } else if matte {
        r#"specular_ior_level="0.05""#
    } else if m.body_atlas {
        r#"specular_tint="0.24 0.48 1" sheen_weight="0.12" sheen_tint="0.06 0.22 0.65""#
    } else {
        ""
    };
    writeln!(
        w,
        r#"<shader name="m{i}"><principled_bsdf name="p" base_color="{color}" metallic="{metal}" roughness="{rough}" coat_weight="{coat}" alpha="{alpha}" emission_strength="{glow}" {reflection}/>"#
    )?;
    if let Some((width, height, data)) = &m.tex {
        let file = format!("t{i}.png");
        png_rgba(&dir.join(&file), *width, *height, data)?;
        writeln!(
            w,
            r#"<image_texture name="tex" filename="{file}" alpha_type="channel_packed" colorspace="sRGB"/>"#
        )?;
        if m.paint {
            writeln!(w, r#"<mix name="skin" color1="{color}"/>"#)?;
            connect(w, "tex alpha", "skin fac")?;
            connect(w, "tex color", "skin color2")?;
            connect(w, "skin color", "p base_color")?;
        } else {
            let dirt_color = param("DirtColor")
                .and_then(|p| p.value.as_nd())
                .map(|a| a.as_f64_vec())
                .unwrap_or_default();
            if m.tire && dirt > 0. && dirt_color.len() >= 3 && packed("DirtSampler", "dust")? {
                let dust = xyz(std::array::from_fn(|k| {
                    (dirt_color[k] as f32).clamp(0., 1.).powf(2.2)
                }));
                writeln!(
                    w,
                    r#"<attribute name="dirt_uv" attribute="DirtUV"/>
                    <image_texture name="dust" filename="dust{i}.png" colorspace="Non-Color"/>
                    <connect from="dirt_uv vector" to="dust vector"/>
                    <separate_color name="channels"/><connect from="dust color" to="channels color"/>
                    <math name="amount" math_type="multiply" value2="{dirt}"/>
                    <connect from="channels r" to="amount value1"/>
                    <mix name="mud" color2="{dust}"/><connect from="amount value" to="mud fac"/>
                    <connect from="tex color" to="mud color1"/><connect from="mud color" to="p base_color"/>"#
                )?;
            } else {
                connect(w, "tex color", "p base_color")?;
            }
            if lantern
                || name.contains("decal")
                || name.contains("badge")
                || name == "vehicle_emissive_alpha"
                || (name == "emissivenight" && rageconv::materials::mapping::needs_overlay_alpha(data))
                || (name == "vehicle_lightsemissive" && !m.body_atlas && s.draw_bucket == 1)
            {
                connect(w, "tex alpha", "p alpha")?;
            }
            if glow > 0. {
                connect(w, "tex color", "p emission_color")?;
            }
        }
    }
    if metallic {
        writeln!(
            w,
            r#"<image_texture name="metal" filename="metal{i}.png" colorspace="Non-Color"/>
            <math name="metal_amount" math_type="multiply" value2="0.55"/>
            <connect from="metal color" to="metal_amount value1"/>
            <connect from="metal_amount value" to="p metallic"/>"#
        )?;
    }
    if bump {
        writeln!(
            w,
            r#"<image_texture name="bump" filename="bump{i}.png" colorspace="Non-Color"/>
            <normal_map name="normal" space="tangent"/>
            <connect from="bump color" to="normal color"/><connect from="normal normal" to="p normal"/>"#
        )?;
    }
    if spec {
        writeln!(
            w,
            r#"<image_texture name="spec" filename="spec{i}.png" colorspace="Non-Color"/>
            <separate_color name="packed"/><connect from="spec color" to="packed color"/>
            <connect from="packed r" to="p specular_ior_level"/>
            <math name="rough" math_type="subtract" value1="1"/>
            <connect from="packed g" to="rough value2"/><connect from="rough value" to="p roughness"/>"#
        )?;
    }
    writeln!(
        w,
        r#"<geometry name="geom"/><transparent_bsdf name="cull"/><mix_closure name="sided"/>"#
    )?;
    connect(w, "geom backfacing", "sided fac")?;
    connect(w, "p BSDF", "sided closure1")?;
    connect(w, "cull BSDF", "sided closure2")?;
    connect(w, "sided closure", "output surface")?;
    writeln!(w, "</shader>")?;
    Ok(())
}

fn mesh(w: &mut impl Write, d: &Draw, tire: bool, bump: bool) -> Result<()> {
    write!(
        w,
        r#"<state shader="m{}" interpolation="smooth"><mesh P=""#,
        d.mat
    )?;
    for v in &d.verts {
        let [x, y, z] = v.p;
        write!(w, "{x} {y} {z} ")?
    }
    write!(w, r#"" N=""#)?;
    for v in &d.verts {
        let [x, y, z] = v.n;
        write!(w, "{x} {y} {z} ")?
    }
    write!(w, r#"" nverts=""#)?;
    for _ in &d.faces {
        write!(w, "3 ")?
    }
    write!(w, r#"" verts=""#)?;
    for &[a, b, c] in &d.faces {
        write!(w, "{a} {b} {c} ")?
    }
    write!(w, r#"" UV=""#)?;
    for &idx in d.faces.iter().flatten() {
        let [u, v] = d.verts[idx].uv;
        write!(w, "{u} {} ", 1. - v)?
    }
    if tire {
        write!(w, r#"" DirtUV=""#)?;
        for &idx in d.faces.iter().flatten() {
            let [u, v] = d.verts[idx].dirt_uv;
            write!(w, "{u} {} ", 1. - v)?;
        }
    }
    if bump {
        write!(w, r#"" tangent=""#)?;
        for &idx in d.faces.iter().flatten() {
            let [x, y, z, _] = d.verts[idx].tangent;
            write!(w, "{x} {y} {z} ")?;
        }
        write!(w, r#"" tangent_sign=""#)?;
        for &idx in d.faces.iter().flatten() {
            write!(w, "{} ", if d.verts[idx].tangent[3] < 0. { 1 } else { -1 })?;
        }
    }
    writeln!(w, r#""/></state>"#)?;
    Ok(())
}

fn block(w: &mut impl Write, mat: &str, p: Point, size: Point) -> Result<()> {
    let [x, y, z] = size.map(|s| s * 0.5);
    writeln!(
        w,
        r#"<transform translate="{}" scale="{x} {y} {z}"><state shader="{mat}"><mesh P="-1 -1 -1 1 -1 -1 1 1 -1 -1 1 -1 -1 -1 1 1 -1 1 1 1 1 -1 1 1" nverts="4 4 4 4 4 4" verts="0 3 2 1 4 5 6 7 0 1 5 4 1 2 6 5 2 3 7 6 3 0 4 7"/></state></transform>"#,
        xyz(p)
    )?;
    Ok(())
}
fn light(
    w: &mut impl Write,
    p: Point,
    at: Point,
    width: f32,
    height: f32,
    power: f32,
    rgb: Point,
) -> Result<()> {
    let z = unit(std::array::from_fn(|k| p[k] - at[k]));
    let x = unit([-z[1], z[0], 0.]);
    let y = cross(z, x);
    writeln!(
        w,
        r#"<transform matrix="{}"><state shader="lamp"><light light_type="area" sizeu="{width}" sizev="{height}" strength="{}"/></state></transform>"#,
        matrix(p, x, y, z),
        xyz(rgb.map(|c| power * c))
    )?;
    Ok(())
}
fn shoreline(w: &mut impl Write) -> Result<()> {
    // Distant silhouettes in the same local frame as the daylight rig.
    for (layer, rgb) in ["0.115 0.19 0.19", "0.28 0.40 0.51"].iter().enumerate() {
        let d = layer as f32;
        write!(
            w,
            r#"<shader name="shore{layer}"><diffuse_bsdf name="rock" color="{rgb}"/><connect from="rock BSDF" to="output surface"/></shader><state shader="shore{layer}"><mesh P=""#
        )?;
        for i in 0..=720 {
            let x = i as f32 / 6. - 60.;
            let y = -55. - 20. * d;
            let height = (1.45
                + d * 1.28
                + 1.1 * (x * 0.18 + d * 4.).sin()
                + 0.42 * (x * 0.46).sin()
                + 0.17 * (x * 2.6).sin()
                + 0.08 * (x * 8.1).sin())
            .max(0.1);
            write!(w, "{x} {y} -1 {x} {} {height} ", y - 6.)?;
        }
        // Keep the distant ridge softly lit across its silhouette triangles.
        write!(
            w,
            r#"" N="{}" nverts="{}" verts=""#,
            "0 0.45 0.893 ".repeat(1442),
            "4 ".repeat(720)
        )?;
        for i in (0..1440).step_by(2) {
            write!(w, "{i} {} {} {} ", i + 1, i + 3, i + 2)?;
        }
        writeln!(w, r#""/></state>"#)?;
    }
    Ok(())
}
/// The studio has no walls behind the camera, and chrome without roughness does not catch the lamps, so it would show one
/// flat grey. Give those reflections a horizon under a bright sky. Every other ray keeps the plain studio backdrop.
fn surroundings(w: &mut impl Write) -> Result<()> {
    // Linear colour by height, from straight down to straight up.
    const SKY: [(f32, Point); 9] = [
        (0., [0.02, 0.018, 0.016]),
        (0.44, [0.06, 0.055, 0.05]),
        (0.495, [0.16, 0.15, 0.14]),
        (0.5, [0.04, 0.042, 0.048]),
        (0.535, [0.05, 0.053, 0.06]),
        (0.545, [1.25, 1.2, 1.12]),
        (0.62, [0.95, 1., 1.08]),
        (0.8, [0.55, 0.63, 0.78]),
        (1., [0.3, 0.37, 0.52]),
    ];
    let ramp: Vec<_> = (0..256)
        .map(|i| {
            let t = i as f32 / 255.;
            let k = SKY.partition_point(|s| s.0 < t).clamp(1, SKY.len() - 1);
            let ((a, low), (b, high)) = (SKY[k - 1], SKY[k]);
            xyz(std::array::from_fn(|c| low[c] + (high[c] - low[c]) * (t - a) / (b - a)))
        })
        .collect();
    writeln!(
        w,
        r#"<background><texture_coordinate name="tc"/><separate_xyz name="axis"/><connect from="tc generated" to="axis vector"/>
 <noise_texture name="skyline" scale="3" detail="4"/><connect from="tc generated" to="skyline vector"/>
 <math name="uneven" math_type="multiply_add" value2="0.22" value3="0.39"/><connect from="skyline fac" to="uneven value1"/>
 <math name="height" math_type="multiply_add" value2="0.5"/><connect from="axis z" to="height value1"/><connect from="uneven value" to="height value3"/>
 <rgb_ramp name="sky" ramp="{}" ramp_alpha="{}" interpolate="true"/><connect from="height value" to="sky fac"/>
 <light_path name="ray"/><mix name="seen" color1="{BACKDROP}"/><connect from="ray is_singular_ray" to="seen fac"/><connect from="sky color" to="seen color2"/>
 <background_shader name="world" strength="1"/><connect from="seen color" to="world color"/><connect from="world background" to="output surface"/></background>"#,
        ramp.join(" "),
        ["1"; 256].join(" ")
    )?;
    Ok(())
}
const BACKDROP: &str = "0.09 0.09 0.09";

fn stage(w: &mut impl Write, kind: &str, scale: f32) -> Result<()> {
    if kind == "boat" {
        writeln!(
            w,
            r#"<background><background_shader name="world" color="0.82 1.25 1.65" strength="1"/><connect from="world background" to="output surface"/></background>"#
        )?;
    } else {
        surroundings(w)?;
    }
    writeln!(
        w,
        r#" <shader name="lamp"><emission name="e" color="1 1 1" strength="1"/><connect from="e emission" to="output surface"/></shader>
 <shader name="tube"><emission name="e" color="1 0.77 0.56" strength="5"/><connect from="e emission" to="output surface"/></shader>"#
    )?;
    for (name, rgb, metal, rough) in [
        ("steel", "0.025 0.027 0.033", 0.62, 0.37),
        ("dark", "0.009 0.009 0.01", 0., 0.4),
        ("concrete", "0.32 0.34 0.36", 0.06, 0.55),
        ("gold", "0.9 0.45 0.06", 0.1, 0.45),
    ] {
        // The unlit walls would turn chrome black where it faces them. Let its reflections through to the surroundings.
        let output = if matches!(name, "steel" | "dark") {
            r#"<transparent_bsdf name="open"/><light_path name="ray"/><mix_closure name="seen"/><connect from="ray is_singular_ray" to="seen fac"/><connect from="p BSDF" to="seen closure1"/><connect from="open BSDF" to="seen closure2"/><connect from="seen closure" to="output surface"/>"#
        } else {
            r#"<connect from="p BSDF" to="output surface"/>"#
        };
        writeln!(
            w,
            r#"<shader name="{name}"><principled_bsdf name="p" base_color="{rgb}" metallic="{metal}" roughness="{rough}"/>{output}</shader>"#
        )?;
    }
    let air = kind == "aircraft";
    let water = kind == "boat";
    let (id, frequency, distance, a, b, rough) = if water {
        (
            "water",
            1.8,
            0.16,
            "0.004 0.046 0.09",
            "0.018 0.29 0.38",
            0.16,
        )
    } else {
        (
            "floor",
            5.2,
            0.018,
            "0.008 0.007 0.006",
            "0.05 0.044 0.04",
            0.39,
        )
    };
    writeln!(
        w,
        r#"<shader name="{id}">
      <texture_coordinate name="tc"/><noise_texture name="grain" scale="{frequency}" detail="7"/>
      <connect from="tc object" to="grain vector"/>
      <mix name="stone" color1="{a}" color2="{b}"/><connect from="grain fac" to="stone fac"/>
      <bump name="relief" strength="0.28" distance="{distance}"/><connect from="grain fac" to="relief height"/>
      <principled_bsdf name="p" metallic="0.24" roughness="{rough}"/>
      <connect from="stone color" to="p base_color"/><connect from="relief normal" to="p normal"/>
      <connect from="p BSDF" to="output surface"/></shader>"#
    )?;
    // Object-space procedural noise needs actual metre coordinates. Scaling
    // a unit cube here stretches concrete grain to the size of the room.
    let ground = if air { "concrete" } else { id };
    let extent = if water { 85 } else { 30 };
    writeln!(
        w,
        r#"<state shader="{ground}"><mesh P="-{extent} -{extent} 0 {extent} -{extent} 0 {extent} {extent} 0 -{extent} {extent} 0" nverts="4" verts="0 1 2 3"/></state>"#
    )?;
    if water {
        shoreline(w)?;
    }
    if !air && !water {
        for i in -4..=4 {
            block(
                w,
                "dark",
                [i as f32 * 2.4 + 0.45, 0., 0.],
                [0.009, 20., 0.002],
            )?;
            block(
                w,
                "dark",
                [0., i as f32 * 2.4 + 0.6, 0.],
                [20., 0.009, 0.002],
            )?;
        }
        block(w, "steel", [0., -5., 3.], [22., 0.12, 6.])?;
        block(w, "steel", [6., 0., 3.], [0.12, 13., 6.])?;
        for i in 0..32 {
            block(w, "dark", [0., -4.91, i as f32 * 0.14], [22., 0.046, 0.024])?;
            block(w, "dark", [5.9, 0., i as f32 * 0.14], [0.04, 12., 0.024])?;
        }
        for x in [-7., -4., -1., 2., 5., 8.] {
            block(w, "dark", [x, -4.7, 2.5], [0.25, 0.36, 5.])?;
            block(w, "steel", [x, -4.49, 2.5], [0.17, 0.08, 5.])?;
            block(w, "tube", [x + 1.5, -4.38, 2.14], [1.48, 0.06, 0.044])?;
            light(
                w,
                [x + 1.5, -4.29, 2.13],
                [x + 1.5, -4.7, 1.],
                1.5,
                0.15,
                90.,
                [1., 0.61, 0.33],
            )?;
        }
        for y in [-4., -1., 2., 5.] {
            block(w, "dark", [5.62, y, 2.5], [0.5, 0.25, 5.])?;
            block(w, "tube", [5.36, y, 1.7], [0.04, 0.055, 1.1])?;
        }
        if scale < 1. {
            light(
                w,
                [-4., 3.8, 2.2],
                [0., 0., 1.],
                5.,
                3.5,
                1050. * (1. - scale),
                [1., 0.8, 0.64],
            )?;
            light(
                w,
                [-3.6, -1., 3.],
                [0., 0., 1.4],
                4.,
                3.,
                1650. * (1. - scale),
                [1., 0.79, 0.6],
            )?;
        }
    } else if air {
        let metre = scale.clamp(0.07, 1.8);
        let pitch = 5. * metre;
        let n = (13. / pitch) as i32;
        for i in -n..=n {
            block(
                w,
                "steel",
                [i as f32 * pitch + 0.15, 0., 0.001],
                [0.025 * metre, 38., 0.002],
            )?;
            block(
                w,
                "steel",
                [0., i as f32 * pitch - 0.45, 0.001],
                [38., 0.025 * metre, 0.002],
            )?;
        }
        for x in [-5.6, 5.6] {
            block(w, "gold", [x, 0., 0.004], [0.16 * metre, 30., 0.002])?;
            block(
                w,
                "gold",
                [x + 0.28 * metre, 0., 0.004],
                [0.05 * metre, 30., 0.002],
            )?;
        }
        block(w, "gold", [0., -5.5, 0.005], [32., 0.16 * metre, 0.002])?;
        block(w, "concrete", [0., -9., 5.], [48., 0.24, 10.])?;
        writeln!(
            w,
            r#"<shader name="sky"><emission name="e" color="0.67 0.82 1" strength="3.8"/><connect from="e emission" to="output surface"/></shader>"#
        )?;
        let bay = (7. * metre).min(4.);
        let n = (15. / bay) as i32 + 1;
        for i in -n..=n {
            let x = i as f32 * bay;
            block(w, "steel", [x, -8.56, 4.], [0.22 * metre, 0.45, 8.])?;
            block(
                w,
                "sky",
                [x + bay / 2., -8.75, 3.4],
                [bay - 0.08 * metre, 0.08, 1.35],
            )?;
            for k in 1..4 {
                block(
                    w,
                    "steel",
                    [x + bay * k as f32 / 4., -8.68, 3.4],
                    [0.07 * metre, 0.08, 1.38],
                )?;
            }
            block(
                w,
                "steel",
                [x + bay / 2., -8.68, 3.4],
                [bay, 0.08, 0.07 * metre],
            )?;
            block(
                w,
                "gold",
                [x, -8.32, 0.75 * metre],
                [0.24 * metre, 0.04, 1.5 * metre],
            )?;
            block(
                w,
                "tube",
                [x + bay / 2., -8.36, 2.36],
                [bay * 0.63, 0.04, 0.06 * metre],
            )?;
            if i % 2 == 0 {
                light(
                    w,
                    [x + bay / 2., -8.1, 2.25],
                    [x + bay / 2., -8.8, 0.65],
                    bay * 0.63,
                    0.15,
                    26. * bay,
                    [1., 0.56, 0.26],
                )?;
            }
            if i.rem_euclid(3) == 1 {
                block(
                    w,
                    "steel",
                    [x + bay / 2., -8.5, 1.1 * metre],
                    [1.15 * metre, 0.15, 2.2 * metre],
                )?;
                block(
                    w,
                    "sky",
                    [x + bay / 2., -8.39, 1.6 * metre],
                    [0.58 * metre, 0.02, 0.52 * metre],
                )?;
            }
        }
        for (p, a, b, power, color) in [
            ([-5., 3., 8.], 9., 5., 2800., [0.91, 0.95, 1.]),
            ([5., -4., 6.], 7., 3., 2600., [0.7, 0.83, 1.]),
            ([4., 7., 4.], 6., 4., 1400., [1., 0.84, 0.66]),
            ([-4., -6., 3.], 5., 2., 950., [1., 0.73, 0.48]),
        ] {
            light(w, p, [0., 0., 1.], a, b, power, color)?;
        }
        return Ok(());
    } else {
        light(
            w,
            [-5., -4., 6.],
            [0., 0., 1.],
            11.,
            6.,
            1550.,
            [0.85, 0.93, 1.],
        )?;
        light(
            w,
            [4., 8., 5.],
            [0., 0., 1.],
            7.,
            6.,
            1240.,
            [1., 0.86, 0.7],
        )?;
        writeln!(
            w,
            r#"<transform rotate="42 -4 6 0"><state shader="lamp"><light light_type="sun" angle="0.1" strength="3.4 3.09 2.62"/></state></transform>"#
        )?;
        return Ok(());
    }
    let mult = 1.;
    for (p, a, b, power, color) in [
        ([-3., 3., 4.], 5., 1.4, 415., [1., 0.93, 0.84]),
        ([2., -0.5, 4.4], 5., 0.7, 525., [0.81, 0.88, 1.]),
        ([1., -3.6, 2.3], 3., 0.5, 460., [1., 0.64, 0.4]),
        ([-4., -1., 1.8], 4., 0.48, 220., [0.75, 0.83, 1.]),
        ([2., 4., 1.6], 2., 1., 230., [1., 0.91, 0.8]),
    ] {
        light(
            w,
            p.map(|v| v * mult),
            [0., 0., mult],
            a * mult,
            b * mult,
            power * mult * mult,
            color,
        )?;
    }
    Ok(())
}
fn camera(draws: &[Draw], angle: f32, kind: &str) -> String {
    let (s, c) = angle.to_radians().sin_cos();
    let (up, flat) = if kind == "aircraft" {
        0.105f32
    } else if kind == "boat" {
        0.088
    } else {
        0.045
    }
    .sin_cos();
    let right = [-c, s, 0.];
    let eye = [s * flat, c * flat, up];
    let vertical = [-s * up, -c * up, flat];
    let mut dist = 0.01f32;
    let mut aim = [0.; 3];
    let fov = 0.231f32;
    let tan = (fov * 0.5).tan();
    for _ in 0..3 {
        dist = 0.01;
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in draws
            .iter()
            .flat_map(|d| d.faces.iter().flatten().map(|&i| d.verts[i].p))
        {
            let v = std::array::from_fn(|k| p[k] - aim[k]);
            let x = dot(v, right);
            let y = dot(v, vertical);
            let z = dot(v, eye);
            dist = dist.max(z + (x.abs() / 1.78).max(y.abs() / 0.88) / tan);
            for (k, a) in [x, y].into_iter().enumerate() {
                lo[k] = lo[k].min(a);
                hi[k] = hi[k].max(a)
            }
        }
        for k in 0..3 {
            aim[k] += right[k] * (lo[0] + hi[0]) * 0.5 + vertical[k] * (lo[1] + hi[1]) * 0.5
        }
    }
    let pos = std::array::from_fn(|k| aim[k] + dist * eye[k]);
    format!(
        r#"<transform matrix="{}"><camera width="{W}" height="{H}" type="perspective" fov="{fov}"/></transform>"#,
        matrix(pos, right, vertical, eye.map(|v| -v))
    )
}

fn gallery_command(
    engine: &Path,
    dir: &Path,
    kind: &str,
    views: &[(&str, f32)],
    device: &str,
) -> Command {
    let mut command = Command::new(engine);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.args([
        "--device",
        device,
        "--background",
        "--quiet",
        "--width",
        &W.to_string(),
        "--height",
        &H.to_string(),
        "--samples",
        "12",
        "--output",
        device,
        "--workshop-gallery",
        "model.xml",
    ]);
    for (i, &(_, angle)) in views.iter().enumerate() {
        let azimuth = if kind == "aircraft" || kind == "boat" {
            angle
        } else {
            angle + 39.
        };
        command
            .arg("--view")
            .arg(format!("view-{i}.xml"))
            .arg((-azimuth).to_string());
    }
    command.arg("scene.xml");
    command
        .current_dir(dir)
        .env("OCIO", engine.parent().unwrap().join("color/config.ocio"))
        .stdin(Stdio::null());
    command
}

// Device detection happens inside the render process. Keep the short probe
// timeout and give each GPU view its own budget, including the first scene load.
fn execute(
    command: &mut Command,
    report: &Path,
    device: &mut String,
    count: usize,
    mut on_frame: impl FnMut(usize) -> Result<()>,
) -> Result<ExitStatus> {
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Preview cancelled".into());
    }
    let mut child = command.stdout(fs::File::create(report)?).spawn()?;
    let mut start = Instant::now();
    let mut completed = 0;
    loop {
        let status = child.try_wait()?;
        // File creation is too early: the PNG writer may still be filling it.
        // Consume only flushed completion lines from this render attempt.
        let text = fs::read_to_string(report).unwrap_or_default();
        let lines = text.rsplit_once('\n').map_or("", |(lines, _)| lines);
        if device == "AUTO" {
            if let Some(name) = lines.lines().find_map(|line| line.strip_prefix("DEVICE ")) {
                *device = name.trim_end().to_owned();
                eprintln!("Cycles render device: {device}");
                start = Instant::now();
            }
        }
        // Also drain frames on successful exit for older gallery executables.
        let ready = if status.is_some_and(|s| s.success()) {
            count
        } else {
            lines.lines().filter(|line| line.starts_with("FRAME ")).count().min(count)
        };
        while completed < ready && !CANCEL.load(Ordering::Relaxed) {
            if let Err(error) = on_frame(completed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            completed += 1;
            start = Instant::now();
        }
        if let Some(status) = status {
            return Ok(status);
        }
        let timeout = match device.as_str() {
            "AUTO" => start.elapsed() > Duration::from_secs(10),
            "CPU" => false,
            _ => start.elapsed() > Duration::from_secs(180),
        };
        let cancelled = CANCEL.load(Ordering::Relaxed);
        if cancelled || timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancelled {
                "Preview cancelled"
            } else if device == "AUTO" {
                "Cycles device detection timed out"
            } else {
                "Cycles GPU timed out"
            }
            .into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn with_cpu_fallback(
    force_cpu: bool,
    mut render: impl FnMut(&mut String) -> Result<()>,
) -> Result<()> {
    let mut device = if force_cpu { "CPU" } else { "AUTO" }.to_owned();
    if force_cpu {
        eprintln!("Cycles render device: CPU");
    }
    match render(&mut device) {
        Err(error) if device != "CPU" && !CANCEL.load(Ordering::Relaxed) => {
            eprintln!("Cycles {device} failed ({error}), retrying on CPU");
            if std::env::var_os("RAGECONV_PREVIEW_STREAM").is_some() {
                let _ = send_preview("reset", &[]);
            }
            device = "CPU".to_owned();
            render(&mut device)
        }
        result => result,
    }
}

fn run(
    engine: &Path,
    dir: &Path,
    output: &Path,
    kind: &str,
    views: &[(&str, f32)],
    device: &mut String,
) -> Result<()> {
    let log = dir.join("cycles.log");
    // A failed GPU job can leave a partial set of images. A CPU retry must
    // produce every frame under its own prefix before any can be published.
    let frames: Vec<_> = (0..views.len())
        .map(|i| dir.join(format!("{device}-{i}.png")))
        .collect();
    let mut command = gallery_command(engine, dir, kind, views, device);
    command.stderr(fs::File::create(&log)?);
    let status = execute(&mut command, &dir.join("progress.txt"), device, views.len(), |i| {
        save_frame(&frames[i], output, views[i].0)
    })?;
    if !status.success() {
        return Err(format!(
            "Cycles {device} {status}: {}",
            fs::read_to_string(&log)?
                .chars()
                .take(500)
                .collect::<String>()
        )
        .into());
    }
    Ok(())
}

fn save_frame(frame: &Path, output: &Path, view: &str) -> Result<()> {
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(frame)?)).read_info()?;
    if (reader.info().width, reader.info().height) != (W as u32, H as u32) {
        return Err(format!(
            "Unexpected Cycles dimensions {}x{}",
            reader.info().width,
            reader.info().height
        )
        .into());
    }
    let mut bytes = vec![0; reader.output_buffer_size().ok_or("Oversized render")?];
    let info = reader.next_frame(&mut bytes)?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err("Unexpected Cycles output bit depth".into());
    }
    let rgb = match info.color_type {
        png::ColorType::Rgb => bytes,
        png::ColorType::Rgba => bytes
            .chunks_exact(4)
            .flat_map(|p| p[..3].iter().copied())
            .collect(),
        _ => return Err("Unexpected Cycles output format".into()),
    };
    save_view(output, view, &rgb)
}

pub(super) fn gallery(
    engine: &Path,
    output: &Path,
    draws: &mut [Draw],
    mats: &[Material],
    shaders: &[Shader],
    assets: &HashMap<String, Texture>,
    dirt: f32,
    kind: &str,
    views: &[(&str, f32)],
) -> Result<()> {
    let temp = tempfile::tempdir_in(output)?;
    let dir = temp.path();
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in draws
        .iter()
        .flat_map(|d| d.faces.iter().flatten().map(|&i| d.verts[i].p))
    {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let length = (hi[1] - lo[1]).max(hi[0] - lo[0]).max(0.01);
    let scale = if kind == "aircraft" {
        10. / length
    } else if kind == "boat" {
        6. / length
    } else {
        (5.6 / length).min(1.)
    };
    for v in draws.iter_mut().flat_map(|d| &mut d.verts) {
        for k in 0..2 {
            v.p[k] -= (lo[k] + hi[k]) * 0.5
        }
        v.p = v.p.map(|x| x * scale);
    }
    let mut w = BufWriter::new(fs::File::create(dir.join("model.xml"))?);
    writeln!(w, "<cycles>")?;
    for (i, m) in mats.iter().enumerate() {
        if draws.iter().any(|d| d.mat == i) {
            surface(
                &mut w,
                dir,
                i,
                m,
                &shaders[i],
                kind == "aircraft",
                assets,
                dirt,
            )?;
        }
    }
    for d in draws.iter() {
        mesh(
            &mut w,
            d,
            mats[d.mat].tire,
            dir.join(format!("bump{}.png", d.mat)).exists(),
        )?;
    }
    writeln!(w, "</cycles>")?;
    w.flush()?;
    let mut file = BufWriter::new(fs::File::create(dir.join("scene.xml"))?);
    writeln!(
        file,
        r#"<cycles><integrator max_bounce="6" transparent_max_bounce="16" use_denoise="true" denoise_use_gpu="true" denoiser_type="openimagedenoise"/>"#
    )?;
    stage(&mut file, kind, scale)?;
    writeln!(file, "</cycles>")?;
    file.flush()?;
    for (i, &(_, angle)) in views.iter().enumerate() {
        fs::write(
            dir.join(format!("view-{i}.xml")),
            format!("<cycles>{}</cycles>", camera(draws, angle, kind)),
        )?;
    }
    let force_cpu = std::env::var("RAGECONV_RENDERER").as_deref() == Ok("cpu");
    with_cpu_fallback(force_cpu, |device| {
        run(engine, dir, output, kind, views, device)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_gallery_command_pairs_each_camera_with_its_studio_angle() {
        let views = [
            ("quarter", -39.),
            ("side", -90.),
            ("rear", -141.),
            ("front", 0.),
        ];
        for (kind, expected) in [
            ("car", [0., 51., 102., -39.]),
            ("boat", [39., 90., 141., 0.]),
            ("aircraft", [39., 90., 141., 0.]),
        ] {
            let command = gallery_command(
                Path::new("cycles.exe"),
                Path::new("."),
                kind,
                &views,
                "AUTO",
            );
            let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
            assert_eq!(args.iter().filter(|&&a| a == "model.xml").count(), 1);
            let cameras: Vec<_> = args.windows(3).filter(|a| a[0] == "--view").collect();
            assert_eq!(cameras.len(), views.len());
            for (i, camera) in cameras.iter().enumerate() {
                assert_eq!(camera[1], format!("view-{i}.xml"));
                assert_eq!(camera[2].parse::<f32>().unwrap(), expected[i]);
            }
        }
    }

    #[test]
    fn failed_gallery_retries_once_on_cpu() {
        let mut attempts = Vec::new();
        with_cpu_fallback(false, |device| {
            attempts.push(device.clone());
            if device == "AUTO" {
                *device = "CUDA".to_owned();
                Err("GPU memory exhausted".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(attempts, ["AUTO", "CPU"]);
    }

    #[test]
    fn failed_cpu_gallery_is_never_retried() {
        for force_cpu in [true, false] {
            let mut attempts = 0;
            assert!(with_cpu_fallback(force_cpu, |device| {
                attempts += 1;
                *device = "CPU".to_owned();
                Err("CPU failed".into())
            })
            .is_err());
            assert_eq!(attempts, 1);
        }
    }

    fn shader_xml(name: &str, paint: bool, aircraft: bool) -> String {
        let dir = tempfile::tempdir().unwrap();
        let s = Shader {
            name: Some(name.into()),
            ..Shader::default()
        };
        let m = Material {
            color: [0.8, 0.3, 0.1],
            tex: Some((1, 1, vec![255, 125, 0, 90])),
            glass: false,
            mirror: false,
            inner: false,
            paint,
            gloss: 0.,
            tire: false,
            uses_livery_uv: false,
            body_atlas: false,
            trim_metal: None,
            pearl: None,
            lit: false,
        };
        let mut xml = Vec::new();
        surface(
            &mut xml,
            dir.path(),
            0,
            &m,
            &s,
            aircraft,
            &HashMap::new(),
            0.,
        )
        .unwrap();
        assert!(dir.path().join("t0.png").is_file());
        String::from_utf8(xml).unwrap()
    }

    #[test]
    fn side_mirror_reflects_studio_without_a_diffuse_swatch() {
        let dir = tempfile::tempdir().unwrap();
        let mut xml = Vec::new();
        let s = Shader { name: Some("vehicle_mesh".into()), ..Default::default() };
        surface(&mut xml, dir.path(), 0, &Material::side_mirror(), &s, false, &HashMap::new(), 0.).unwrap();
        let xml = String::from_utf8(xml).unwrap();
        assert!(xml.contains(r#"metallic="1" roughness="0.035" coat_weight="0" alpha="1""#));
        assert!(!xml.contains("image_texture"));
    }

    #[test]
    fn only_polished_chrome_sees_the_surroundings() {
        let draw = |kind| {
            let mut xml = Vec::new();
            stage(&mut xml, kind, 1.).unwrap();
            String::from_utf8(xml).unwrap()
        };
        let car = draw("car");
        assert!(car.contains(&format!(r#"<mix name="seen" color1="{BACKDROP}"/><connect from="ray is_singular_ray" to="seen fac"/>"#)));
        let ramp = car.split(r#" ramp=""#).nth(1).unwrap().split('"').next().unwrap();
        let ramp: Vec<f32> = ramp.split(' ').map(|v| v.parse().unwrap()).collect();
        assert_eq!(ramp.len(), 256 * 3);
        assert!(ramp.iter().all(|v| (0.0..=1.25).contains(v)));
        // Dark ground below the horizon and a bright sky above it.
        assert!(ramp[3 * 100] < 0.1 && ramp[3 * 150] > 0.9);
        // One switch for the backdrop, and one for each of the two wall finishes.
        assert_eq!(car.matches("is_singular_ray").count(), 3);

        // Open water already surrounds a boat with bright sky.
        assert!(draw("boat").contains(r#"color="0.82 1.25 1.65""#));
    }

    #[test]
    fn calibrated_trim_uses_one_finish_and_retains_colour() {
        use rageconv::value::{Dict, NdArray, Value};
        let sampler = |param: &str, name: &str| {
            let mut fields = Dict::new();
            fields.set("name", name);
            ShaderParam { name: Some(param.into()), value: Value::Dict(fields), ..Default::default() }
        };
        let shader = Shader {
            name: Some("vehicle_mesh".into()),
            params: vec![
                sampler("DiffuseSampler", "chrome"),
                sampler("SpecSampler", "vehicle_generic_smallspecmap"),
                sampler("BumpSampler", "blank_normal"),
                ShaderParam { name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &[2., 5., 5.])), ..Default::default() },
            ],
            ..Default::default()
        };
        let tint = Texture { width: 4, height: 4, dxgi_format: 28,
            mips: vec![[224, 32, 24, 255].repeat(16)].into(), ..Default::default() };
        let assets = HashMap::from([("chrome".into(), tint)]);
        let m = material(&shader, &assets, &Default::default(), false, None, None);
        assert_eq!(m.color, [255., 228., 228.]);
        let dir = tempfile::tempdir().unwrap();
        let mut xml = Vec::new();
        surface(&mut xml, dir.path(), 0, &m, &shader, false, &assets, 0.).unwrap();
        let xml = String::from_utf8(xml).unwrap();
        assert!(xml.contains(r#"metallic="1" roughness="0""#));
        assert!(xml.contains(&xyz(linear(m.color))));
        assert!(!xml.contains("image_texture"));

        // Trim made matte in Workshop shows its own colour, as in the game.
        let mut m = m;
        matte_trim(&shader, &assets, &mut m);
        assert_eq!(m.tex, Some((1, 1, vec![224, 32, 24, 255])));
        let mut xml = Vec::new();
        surface(&mut xml, dir.path(), 1, &m, &shader, false, &assets, 0.).unwrap();
        let xml = String::from_utf8(xml).unwrap();
        assert!(xml.contains(r#"metallic="0" roughness="0.95""#), "{xml}");
    }

    #[test]
    fn missing_shared_black_keeps_the_independent_finish() {
        use rageconv::value::{Dict, NdArray, Value};
        let sampler = |param: &str, name: &str| {
            let mut fields = Dict::new();
            fields.set("name", name);
            ShaderParam {
                name: Some(param.into()),
                value: Value::Dict(fields),
                ..Default::default()
            }
        };
        let mut shader = Shader {
            name: Some("vehicle_mesh".into()),
            params: vec![
                sampler("DiffuseSampler", "Black"),
                sampler("SpecSampler", "#31"),
                ShaderParam {
                    name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &[2., 5., 5.])),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let texture = Texture {
            width: 4, height: 4, dxgi_format: 28,
            mips: vec![[90, 204, 90, 255].repeat(16)].into(),
            ..Default::default()
        };
        let mut assets = HashMap::from([("#31".into(), texture.clone())]);
        let m = material(&shader, &assets, &Default::default(), false, None, None);
        assert_eq!(m.color, [10.; 3]);
        assert!(m.tex.is_none());
        assert!((m.gloss - 0.8).abs() < 0.001);
        let dir = tempfile::tempdir().unwrap();
        let mut xml = Vec::new();
        surface(&mut xml, dir.path(), 0, &m, &shader, false, &assets, 0.).unwrap();
        assert!(dir.path().join("spec0.png").exists());
        let xml = String::from_utf8(xml).unwrap();
        assert!(xml.contains(r#"to="p roughness""#));
        assert!(xml.contains(r#"to="p specular_ior_level""#));

        // A polished swatch uses the studio metal, without a second specular layer.
        assets.get_mut("#31").unwrap().mips[0] = [126, 255, 126, 255].repeat(16);
        let polished = material(&shader, &assets, &Default::default(), false, None, None);
        assert_eq!(polished.color, [160., 162., 164.]);
        let mut xml = Vec::new();
        surface(&mut xml, dir.path(), 1, &polished, &shader, false, &assets, 0.).unwrap();
        assert!(String::from_utf8(xml).unwrap().contains(r#"metallic="0.98" roughness="0.16""#));
        assert!(!dir.path().join("spec1.png").exists());
        shader.params.push(sampler("BumpSampler", "grain"));
        let grain = material(&shader, &assets, &Default::default(), false, None, None);
        assert_eq!(grain.color, [10.; 3]);
        shader.params.pop();

        use rageconv::materials::mapping::mesh_trim_finish;
        assets.insert("black".into(), texture);
        assert!(mesh_trim_finish(&shader, |n| assets.get(n)).is_none());
        assets.remove("black");
        shader.params[2].value = Value::Nd(NdArray::from_f32(vec![3], &[2., 1., 1.]));
        assert!(mesh_trim_finish(&shader, |n| assets.get(n)).is_none());
    }

    #[test]
    fn paint_blends_over_body_while_decals_cut_out() {
        let body = shader_xml("vehicle_paint3", true, false);
        assert!(body.contains(r#"from="tex alpha" to="skin fac""#));
        assert!(!body.contains(r#"to="p alpha""#));
        for name in ["vehicle_decal", "emissivenight"] {
            let overlay = shader_xml(name, false, false);
            assert!(overlay.contains(r#"from="tex alpha" to="p alpha""#), "{name}");
        }
    }

    #[test]
    fn aircraft_paint_uses_matte_finish() {
        let xml = shader_xml("vehicle_paint3", true, true);
        assert!(xml.contains(r#"roughness="0.52" coat_weight="0.08""#));
        assert!(shader_xml("vehicle_paint3", true, false).contains(r#"roughness="0.235""#));
    }

    #[test]
    fn shaders_cull_backfaces_with_transparent_bsdf() {
        let xml = shader_xml("vehicle_paint3", true, false);
        assert!(xml.contains(r#"<geometry name="geom"/><transparent_bsdf name="cull"/><mix_closure name="sided"/>"#));
        assert!(xml.contains(r#"from="geom backfacing" to="sided fac""#));
        assert!(xml.contains(r#"from="p BSDF" to="sided closure1""#));
        assert!(xml.contains(r#"from="cull BSDF" to="sided closure2""#));
        assert!(xml.contains(r#"from="sided closure" to="output surface""#));
    }
}
