//! Port of rageconv/preview_style.py: GTA V source variations (vehicles.meta / carvariations.meta) for the
//! showroom and vehicle conversion. rageconv/preview.py is not needed (preview_style does not import it).
//!
//! `model_entry` returns an owned `Element` mirroring the xml.etree.ElementTree API the callers use
//! (`findtext`, `find`, `findall`, `iter`, `get`, children, `text`, `attrib`).
use std::path::Path;

/// Approximate sRGB swatches indexed by GTA V color ID (0..222).
pub const COLORS: [&str; 223] = [
    "0d1116", "1c1d21", "32383d", "454b4f", "999da0", "c2c4c6", "979a97", "637380", "63625c",
    "3c3f47", "444e54", "1d2129", "13181f", "26282a", "515554", "151921", "1e2429", "333a3c",
    "8c9095", "39434d", "506272", "1e232f", "363a3f", "a0a199", "d3d3d3", "b7bfca", "778794",
    "c00e1a", "da1918", "b6111b", "a51e23", "7b1a22", "8e1b1f", "6f1818", "49111d", "b60f25",
    "d44a17", "c2944f", "f78616", "cf1f21", "732021", "f27d20", "ffc91f", "9c1016", "de0f18",
    "8f1e17", "a94744", "b16c51", "371c25", "132428", "122e2b", "12383c", "31423f", "155c2d",
    "1b6770", "66b81f", "22383e", "1d5a3f", "2d423f", "45594b", "65867f", "222e46", "233155",
    "304c7e", "47578f", "637ba7", "394762", "d6e7f1", "76afbe", "345e72", "0b9cf1", "2f2d52",
    "282c4d", "2354a1", "6ea3c6", "112552", "1b203e", "275190", "608592", "2446a8", "4271e1",
    "3b39e0", "1f2852", "253aa7", "1c3551", "4c5f81", "58688e", "74b5d8", "ffcf20", "fbe212",
    "916532", "e0e13d", "98d223", "9b8c78", "503218", "473f2b", "221b19", "653f23", "775c3e",
    "ac9975", "6c6b4b", "402e2b", "a4965f", "46231a", "752b19", "bfae7b", "dfd5b2", "f7edd5",
    "3a2a1b", "785f33", "b5a079", "fffff6", "eaeaea", "b0ab94", "453831", "2a282b", "726c57",
    "6a747c", "354158", "9ba0a8", "5870a1", "eae6de", "dfddd0", "f2ad2e", "f9a458", "83c566",
    "f1cc40", "4cc3da", "4e6443", "bcac8f", "f8b658", "fcf9f1", "fffffb", "81844c", "ffffff",
    "f21f99", "fdd6cd", "df5891", "f6ae20", "b0ee6e", "08e9fa", "0a0c17", "0c0d18", "0e0d14",
    "9f9e8a", "621276", "0b1421", "11141a", "6b1f7b", "1e1d22", "bc1917", "2d362a", "696748",
    "7a6c55", "c3b492", "5a6352", "81827f", "afd6e4", "7a6440", "7f6a48",
    // MP100 gold spec (DurtyFree/gta-v-data-dumps, vehicleColors.json).
    "ffd859",
    // Representative single-angle swatches for the 161-based chameleon
    // layout (https://forum.cfx.re/t/4869883). Packs can remap these slots.
    // 161–170 anodized
    "cf1020", "5e1224", "8025a0", "174ed8", "13804c", "afff00", "b87333", "cd7f32", "f7e7ce", "ffd700",
    // 171–195 color flips
    "138d9a", "93743e", "696130", "17b48c", "526280", "485aa0", "a25753", "565fad", "625cd9", "ad5ace",
    "16858d", "a82d6c", "636073", "954389", "e56378", "733741", "9966c5", "a25867", "e04853", "ef4521",
    "b85478", "966175", "bc9edb", "ba3549", "405ec8",
    // 196–209 pearls
    "123721", "104545", "142852", "301934", "343047", "99e580", "add8e6", "ffb6c1", "f2f0e6",
    "eaadea", "ffee4d", "00a550", "225dd0", "fff2c9",
    // 210–222 prismatic, oil spill and holographic
    "f4f6ff", "383941", "1d274d", "34214e", "eb238a", "681823", "153b28", "13131b",
    "191724", "201c28", "a19ec2", "1a1c22", "f3f5f7",
];

/// Owned XML element with the ElementTree semantics the callers rely on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub tag: String,
    /// attributes in document order
    pub attrib: Vec<(String, String)>,
    /// text before the first child element (None when absent)
    pub text: Option<String>,
    pub children: Vec<Element>,
}

impl Element {
    fn from_node(n: roxmltree::Node) -> Element {
        let tag = match n.tag_name().namespace() {
            Some(ns) => format!("{{{ns}}}{}", n.tag_name().name()),
            None => n.tag_name().name().to_string(),
        };
        let attrib = n
            .attributes()
            .map(|a| {
                let k = match a.namespace() {
                    Some(ns) => format!("{{{ns}}}{}", a.name()),
                    None => a.name().to_string(),
                };
                (k, a.value().to_string())
            })
            .collect();
        // ElementTree .text: all character data before the first child element
        let mut text: Option<String> = None;
        for c in n.children() {
            if c.is_element() {
                break;
            }
            if c.is_text() {
                text.get_or_insert_with(String::new)
                    .push_str(c.text().unwrap_or(""));
            }
        }
        let children = n
            .children()
            .filter(|c| c.is_element())
            .map(Element::from_node)
            .collect();
        Element {
            tag,
            attrib,
            text,
            children,
        }
    }

    /// `len(e)`: number of child elements.
    pub fn len(&self) -> usize {
        self.children.len()
    }
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// `e.get(key, default)`
    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrib
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// `findall(path)` for simple 'a/b/c' paths of child tags.
    pub fn findall(&self, path: &str) -> Vec<&Element> {
        let mut cur: Vec<&Element> = vec![self];
        for part in path.split('/') {
            cur = cur
                .into_iter()
                .flat_map(|e| e.children.iter().filter(|c| c.tag == part))
                .collect();
        }
        cur
    }

    /// `find(path)`
    pub fn find(&self, path: &str) -> Option<&Element> {
        self.findall(path).into_iter().next()
    }

    /// `findtext(path, default)`: text of the first match ("" when it has none), `default` when nothing matches.
    pub fn findtext(&self, path: &str, default: &str) -> String {
        match self.find(path) {
            Some(e) => e.text.clone().unwrap_or_default(),
            None => default.to_string(),
        }
    }

    /// `iter(tag)`: this element and its descendants in document order.
    pub fn iter<'a>(&'a self, tag: &'a str) -> Vec<&'a Element> {
        let mut out = vec![];
        fn rec<'a>(e: &'a Element, tag: &str, out: &mut Vec<&'a Element>) {
            if e.tag == tag {
                out.push(e);
            }
            for c in &e.children {
                rec(c, tag, out);
            }
        }
        rec(self, tag, &mut out);
        out
    }
}

/// Python `str.strip()` (Unicode whitespace).
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace())
}

fn parse_xml(data: &[u8]) -> Option<Element> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    // expat decodes the declared encoding; only UTF-8 (and its ASCII subset) is supported here.
    let text = std::str::from_utf8(data).ok()?;
    let text = crate::gta5::meta_xml(text);
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(&text, opts).ok()?;
    Some(Element::from_node(doc.root_element()))
}

pub(crate) fn meta_root(folder: &Path, filename: &str) -> Option<Element> {
    let path = folder.join(filename);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 8_000_000 {
        return None;
    }
    let data = std::fs::read(&path).ok()?;
    if data
        .to_ascii_uppercase()
        .windows(9)
        .any(|w| w == b"<!DOCTYPE")
    {
        return None;
    }
    parse_xml(&data)
}

pub fn model_entry(folder: &Path, filename: &str, model: &str) -> Option<Element> {
    let root = meta_root(folder, filename)?;
    let m = model.to_lowercase();
    root.iter("Item")
        .into_iter()
        .find(|row| py_strip(&row.findtext("modelName", "")).to_lowercase() == m)
        .cloned()
}

/// Python `float(str)` for the simple numeric strings of .meta files.
fn py_float(s: &str) -> Option<f64> {
    let t = py_strip(s).replace('_', "");
    let l = t.to_lowercase();
    match l.trim_start_matches(['+', '-']) {
        "inf" | "infinity" | "nan" => {}
        _ => {
            if !t
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
            {
                return None;
            }
        }
    }
    t.parse::<f64>().ok()
}

/// Use a stable midpoint of the vehicle's allowed dirt range.
pub fn preview_dirt(folder: &Path, model: &str) -> f64 {
    let Some(row) = model_entry(folder, "vehicles.meta", model) else {
        return 0.0;
    };
    let mut v = vec![];
    for key in ["dirtLevelMin", "dirtLevelMax"] {
        let Some(e) = row.find(key) else { return 0.0 };
        let Some(x) = py_float(e.get("value").unwrap_or("0")) else {
            return 0.0;
        };
        v.push(x);
    }
    let (lo, hi) = (v[0], v[1]);
    if 0.0 <= lo && lo <= hi && hi <= 1.0 {
        (lo + hi) / 2.0
    } else {
        0.0
    }
}

pub fn watercraft(folder: &Path, model: &str, bones: &[String]) -> bool {
    if let Some(row) = model_entry(folder, "vehicles.meta", model) {
        return py_strip(&row.findtext("type", "")).to_uppercase() == "VEHICLE_TYPE_BOAT"
            || py_strip(&row.findtext("vehicleClass", "")).to_uppercase() == "VC_BOAT";
    }
    let has = |n: &str| bones.iter().any(|b| b == n);
    has("static_prop") && (has("rudder") || has("handlebars")) && !has("wheel_lf")
}

pub fn motorcycle(folder: &Path, model: &str, bones: &[String]) -> bool {
    let Some(row) = model_entry(folder, "vehicles.meta", model) else {
        return ["handlebars", "forks_u", "forks_l", "wheel_lf", "wheel_lr"]
            .iter()
            .all(|n| bones.iter().any(|b| b == n));
    };
    matches!(
        py_strip(&row.findtext("type", "")).to_uppercase().as_str(),
        "VEHICLE_TYPE_BIKE" | "VEHICLE_TYPE_BICYCLE"
    ) || matches!(
        py_strip(&row.findtext("vehicleClass", ""))
            .to_uppercase()
            .as_str(),
        "VC_MOTORCYCLE" | "VC_CYCLE"
    )
}

#[test]
fn fixed_wing_evidence_without_ailerons() {
    let matches = |bones: &[&str]| fixed_wing_bones(|n| bones.contains(&n));
    assert!(matches(&["wing_l", "wing_r", "afterburner"]));
    assert!(matches(&["wing_l", "wing_r", "gear_f"]));
    assert!(!matches(&["wing_l", "wing_r"]));
    assert!(!matches(&["wing_l", "afterburner"]));
}

pub fn fixed_wing_bones(has: impl Fn(&str) -> bool) -> bool {
    has("wing_l") && has("wing_r")
        && (has("afterburner") || has("gear_f") || (has("aileron_l") && has("aileron_r")))
}

pub fn aircraft(folder: &Path, model: &str, bones: &[String]) -> bool {
    let Some(row) = model_entry(folder, "vehicles.meta", model) else {
        return fixed_wing_bones(|n| bones.iter().any(|b| b == n));
    };
    matches!(
        py_strip(&row.findtext("type", "")).to_uppercase().as_str(),
        "VEHICLE_TYPE_PLANE" | "VEHICLE_TYPE_HELI" | "VEHICLE_TYPE_BLIMP" | "VEHICLE_TYPE_AUTOGYRO"
    ) || matches!(
        py_strip(&row.findtext("vehicleClass", ""))
            .to_uppercase()
            .as_str(),
        "VC_PLANE" | "VC_HELICOPTER"
    )
}

fn hex_rgb(s: &str) -> (u8, u8, u8) {
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
    (b(0), b(2), b(4))
}

/// Both char arrays and nested Item elements encode positional palette slots.
/// Keep malformed values in place so a later colour cannot change slots.
fn paint_indices(row: &Element) -> Vec<Option<usize>> {
    let Some(indices) = row.find("indices") else { return Vec::new() };
    let parse = |s: &str| {
        let s = s.trim();
        s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse().ok()).flatten()
    };
    if indices.children.is_empty() {
        indices.text.as_deref().unwrap_or("")
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(parse)
            .collect()
    } else {
        indices.findall("Item").into_iter()
            .map(|item| item.get("value").and_then(parse))
            .collect()
    }
}

/// A local paint choice uses the source variation schema so the gallery and
/// installed vehicle can share a finish without rewriting the imported file.
fn local_paint(folder: &Path, model: &str) -> Option<Element> {
    model_entry(folder, "workshop-paint.meta", model)
        .filter(|row| {
            let items = row.findall("colors/Item");
            let [item] = items.as_slice() else { return false };
            matches!(paint_indices(item).as_slice(), [Some(a), Some(b), ..]
                if *a < COLORS.len() && *b < COLORS.len())
        })
}

fn paint_variation(folder: &Path, model: &str) -> Option<Element> {
    local_paint(folder, model).or_else(|| model_entry(folder, "carvariations.meta", model))
}

use crate::paint_choice::PaintChoice;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PaintFinish { Standard, Metallic, Matte, Brushed, Chrome, Worn, Anodized, Chameleon, Pearl }

impl PaintFinish {
    // GTA V colour IDs, not the palette indices of the target shader.
    // The RGB table alone cannot distinguish chrome or matte paint.
    fn of(id: usize) -> Self {
        match id {
            120 => Self::Chrome,
            160 => Self::Metallic,
            161..=170 => Self::Anodized,
            196..=209 => Self::Pearl,
            171..=195 | 210..=222 => Self::Chameleon,
            117..=119 | 159 => Self::Brushed,
            12..=14 | 39..=42 | 55 | 82..=84 | 128 | 131 | 148..=149 | 151..=156 => Self::Matte,
            21..=26 | 46..=48 | 58..=60 | 85..=87 | 113..=116 | 121..=123 => Self::Worn,
            0..=11 | 27..=38 | 49..=54 | 61..=74 | 88..=107 | 111..=112 | 135..=138
                | 141..=143 | 145 | 147 | 150 | 158 => Self::Metallic,
            _ => Self::Standard,
        }
    }

    /// Estimated linear metalness and roughness for preview and single-layer panels.
    /// Chrome uses the native exterior preset in the game.
    pub fn response(self) -> [u8; 2] {
        match self {
            Self::Chrome => [255, 0],
            Self::Anodized => [222, 54],
            Self::Chameleon => [180, 48],
            Self::Pearl => [105, 50],
            Self::Brushed => [255, 89],
            Self::Matte => [0, 218],
            Self::Worn => [0, 153],
            Self::Metallic => [143, 60],
            Self::Standard => [36, 60],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Paint {
    pub id: Option<usize>,
    pub rgb: [u8; 3],
    pub finish: PaintFinish,
}

impl Paint {
    fn from_id(id: usize) -> Option<Self> {
        let (r,g,b) = hex_rgb(COLORS.get(id)?);
        let finish = PaintFinish::of(id);
        let rgb = if finish == PaintFinish::Chrome { [255; 3] } else { [r,g,b] };
        Some(Self { id: Some(id), rgb, finish })
    }

    pub fn native_chrome(self, shader: &crate::ir::Shader, layered: bool) -> bool {
        self.finish == PaintFinish::Chrome && !layered
            && crate::materials::mapping::mesh_texture(shader, "DiffuseSampler2").is_none()
    }

    pub fn hex(self) -> String {
        let [r,g,b] = self.rgb;
        format!("{r:02x}{g:02x}{b:02x}")
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct FactoryRow {
    pub row: usize,
    pub primary: Paint,
    pub secondary: Paint,
    pub indices: Vec<Option<usize>>,
    pub liveries: Vec<usize>,
    #[serde(skip)]
    livery_flags: Vec<Option<bool>>,
}

#[derive(Default)]
pub struct FactoryPalette {
    pub rows: Vec<FactoryRow>,
    pub unsupported: Vec<usize>,
}

impl FactoryPalette {
    /// Use the gallery's visibility thresholds for automatic car paint only.
    /// Take a whole authored row, without switching liveries or adding/removing chrome.
    pub fn automatic(&self, folder: &Path, model: &str) -> Option<&FactoryRow> {
        let first = self.rows.first()?;
        let peak = |p: Paint| p.rgb.into_iter().max().unwrap();
        if self.rows.len() == 1 || peak(first.primary) > 40
            || !model_entry(folder, "vehicles.meta", model).is_some_and(|v|
                v.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR"))
        {
            return Some(first);
        }
        let chrome = |p: Paint| p.finish == PaintFinish::Chrome;
        self.rows.iter().skip(1).find(|r| {
            peak(r.primary) >= 96
                && chrome(r.primary) == chrome(first.primary)
                && chrome(r.secondary) == chrome(first.secondary)
                && r.livery_flags == first.livery_flags
        }).or(Some(first))
    }
}

pub fn factory_palette(folder: &Path, model: &str) -> FactoryPalette {
    let Some(variation) = paint_variation(folder, model) else { return FactoryPalette::default() };
    let mut unsupported = Vec::new();
    let rows = variation.findall("colors/Item").into_iter().enumerate().filter_map(|(i, item)| {
        let indices = paint_indices(item);
        // A missing second slot inherits the primary. An explicit unknown ID
        // must never become a different paint or renumber subsequent rows.
        let primary = indices.first().copied().flatten().and_then(Paint::from_id);
        let secondary = match indices.get(1) {
            None => primary,
            Some(id) => id.and_then(Paint::from_id),
        };
        let (Some(primary), Some(secondary)) = (primary, secondary) else {
            unsupported.push(i + 1);
            return None;
        };
        let livery_flags: Vec<_> = item.findall("liveries/Item").iter()
            .map(|flag| flag.get("value")?.parse::<bool>().ok()).collect();
        let liveries = livery_flags.iter().enumerate()
            .filter_map(|(index, &flag)| (flag == Some(true)).then_some(index + 1)).collect();
        Some(FactoryRow { row: i + 1, primary, secondary, indices, liveries, livery_flags })
    }).collect();
    FactoryPalette { rows, unsupported }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VehiclePaint {
    pub primary: Option<Paint>,
    pub secondary: Option<Paint>,
    pub pearl: Option<[u8; 3]>,
    pub dashboard: Option<[u8; 3]>,
    pub row: Option<usize>,
}

pub fn panel_pattern(shader: &crate::ir::Shader, assets: &std::collections::HashMap<String, crate::ir::Texture>) -> Option<String> {
    let name = crate::materials::mapping::mesh_texture(shader, "DiffuseSampler")?.to_lowercase();
    let tex = assets.get(&name)?;
    if tex.width.min(tex.height) <= 0 || tex.width.max(tex.height) > 8192 { return None; }
    let rgba = crate::textures::decode::decode_rgba(tex.mips.first()?, tex.width as usize,
        tex.height as usize, tex.dxgi_format).ok()?.data;
    let first = rgba.get(..3)?;
    rgba.chunks_exact(4).any(|p| (0..3).any(|i| p[i].abs_diff(first[i]) > 8)).then_some(name)
}

impl VehiclePaint {
    pub fn pair(self, folder: &Path, model: &str, bones: &[String]) -> (String, String) {
        match self.primary {
            Some(p) => (p.hex(), self.secondary.unwrap_or(p).hex()),
            None => paints(folder, model, None, bones),
        }
    }

    pub fn panel(self, shader: &crate::ir::Shader, supplied: impl FnOnce(&str) -> bool) -> Option<Paint> {
        let name = shader.name.as_deref()?;
        let selector = crate::materials::mapping::mesh_selector(shader)?;
        if (name.starts_with("vehicle_paint") || plain_primary_trim(shader, supplied)) && selector.starts_with(&[2.,1.,1.]) {
            self.primary
        } else if (name.starts_with("vehicle_paint") || name == "vehicle_mesh" || name == "vehicle_tire")
            && selector.starts_with(&[2.,2.,2.]) {
            self.secondary
        } else {
            None
        }
    }
}

/// Resolve the same source row for the gallery and every exported LOD.
/// An explicit Workshop livery always wins over an automatic factory sign.
pub fn resolve_paint(
    folder: &Path, model: &str, choice: PaintChoice, drawable: &crate::ir::Drawable,
    assets: &std::collections::HashMap<String, crate::ir::Texture>, selected: Option<&str>,
) -> Result<(VehiclePaint, LocalFinish), String> {
    let mut local = selected_finish(folder, model, drawable, assets, selected);
    let palette = factory_palette(folder, model);
    let rows = &palette.rows;
    let row = match choice {
        PaintChoice::Original => palette.automatic(folder, model),
        PaintChoice::Factory(n) => Some(rows.iter().find(|r| r.row == n)
            .ok_or_else(|| format!("Factory paint row {n} is unavailable for {model}"))?),
        PaintChoice::Colour(_) | PaintChoice::Unlocked => rows.first(),
    };
    let mut paint = VehiclePaint::default();
    if let Some(r) = row {
        let colour = |i: usize| r.indices.get(i).copied().flatten().and_then(Paint::from_id).map(|p| p.rgb);
        paint.primary = Some(r.primary);
        paint.secondary = Some(r.secondary);
        paint.row = Some(r.row);
        paint.dashboard = colour(5);
        if r.primary.finish == PaintFinish::Metallic {
            paint.pearl = colour(2).filter(|&p| p != r.primary.rgb);
        }
        if selected.is_none() && drawable.extras.get("kit_livery").is_none() && rows.len() > 1 {
            let previous = std::mem::take(&mut local.liveries);
            for i in previous.keys() { local.bindings.remove(i); }
            local.factory_pair = None;
            for (i, shader) in drawable.shaders.iter().enumerate() {
                if !matches!(shader.name.as_deref(), Some("vehicle_paint3" | "vehicle_paint4"))
                    || !crate::materials::mapping::mesh_selector(shader).is_some_and(|s| s.starts_with(&[2.,1.,1.])) { continue; }
                let Some(second) = crate::materials::mapping::mesh_texture(shader, "DiffuseSampler2") else {continue};
                let second = second.to_lowercase();
                let Some((prefix, number)) = crate::materials::mapping::sign_name(&second) else {continue};
                // Prefer a complete matching overlay over a blank default when
                // the selected row enables both.
                let enabled = || r.liveries.iter().map(|slot| format!("{prefix}_sign_{slot}"));
                let previous = previous.get(&i).filter(|name| enabled().any(|key| key == **name));
                if let Some(name) = previous.cloned().or_else(|| enabled()
                    .find(|name| assets.get(name).is_some_and(|t| !t.mips.is_empty()))) {
                    local.bindings.insert(i, name.clone());
                    local.liveries.insert(i, name);
                } else if r.liveries.is_empty() && number > 0
                    && r.livery_flags.get(number as usize - 1) == Some(&Some(false)) {
                    // A short flag list says nothing about higher numbered signs.
                    local.bindings.insert(i, String::new());
                }
            }
        }
    }
    if let PaintChoice::Colour(rgb) = choice {
        let custom = Some(Paint { id: None, rgb, finish: PaintFinish::Standard });
        if paint.primary == paint.secondary { paint.secondary = custom; }
        paint.primary = custom;
        paint.pearl = None;
    }
    Ok((paint, local))
}

#[test]
fn both_paint_encodings_share_slots_liveries_and_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, data: &str| {
        std::fs::write(folder.join(file),
            format!("<root><Item><modelName>TEST</modelName>{data}</Item></root>")).unwrap();
    };
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type><flags>FLAG_HAS_LIVERY</flags>");
    let text = r#"<indices content="char_array">119, 120 0 156 1 35</indices>"#;
    let nested = r#"<indices>
        <Item value="119"/><Item value=" 120 "/><Item value="0"/>
        <Item value="156"/><Item value="1"/><Item value="35"/>
    </indices>"#;
    for indices in [text, nested] {
        let data = format!(r#"<colors><Item>{indices}<liveries>
            <Item value="false"/><Item value="true"/></liveries></Item></colors>"#);
        write("carvariations.meta", &data);
        let palette = factory_palette(folder, "test");
        let row = &palette.rows[0];
        assert_eq!(row.indices, [119, 120, 0, 156, 1, 35].map(Some));
        assert_eq!(row.primary.finish, PaintFinish::Brushed);
        assert_eq!(row.secondary.finish, PaintFinish::Chrome);
        assert_eq!(factory_livery(folder, "test"), Some(2));
        assert_eq!(dashboard_paint(folder, "test"), Some(Paint::from_id(35).unwrap().rgb));
        assert_eq!(trim_light_colour(folder, "test"), dashboard_paint(folder, "test"));
        assert_eq!(car_pearl(folder, "test"), Some(Paint::from_id(0).unwrap().rgb));
        assert_eq!(paints(folder, "test", None, &[]), (COLORS[119].into(), COLORS[120].into()));
    }
    let bad = r#"<indices><Item value="12"/><Item/><Item value="120"/></indices>"#;
    write("carvariations.meta", &format!("<colors><Item>{text}</Item><Item>{bad}</Item><Item>{nested}</Item></colors>"));
    let palette = factory_palette(folder, "test");
    assert_eq!(palette.unsupported, [2]);
    assert_eq!(palette.rows[1].row, 3);
    assert_eq!(palette.rows[0].indices, palette.rows[1].indices);
    write("workshop-paint.meta", &format!("<colors><Item>{nested}</Item></colors>"));
    assert_eq!(factory_palette(folder, "test").rows.len(), 1);
}

#[test]
fn extended_factory_colours_keep_source_indices_and_finish() {
    let dir = tempfile::tempdir().unwrap();
    let rows = ["12 134", "12 157", "12 168 0 0", "12 999", "199 222", "161", "999 0"];
    let xml: String = rows.iter().map(|ids| format!("<Item><indices>{ids}</indices></Item>")).collect();
    std::fs::write(dir.path().join("carvariations.meta"),
        format!("<root><Item><modelName>test</modelName><colors>{xml}</colors></Item></root>")).unwrap();
    let palette = factory_palette(dir.path(), "test");
    assert_eq!(palette.unsupported, [4, 7]);
    assert_eq!(palette.rows[3].row, 5);
    assert_eq!(palette.rows[3].primary.finish, PaintFinish::Pearl);
    assert_eq!(palette.rows[3].secondary.finish, PaintFinish::Chameleon);
    assert_eq!(palette.rows[4].primary, palette.rows[4].secondary);
    let resolve = |i| resolve_paint(dir.path(), "test", PaintChoice::Factory(i),
        &Default::default(), &Default::default(), None);
    let (paint, _) = resolve(3).unwrap();
    assert_eq!(paint.primary.unwrap().id, Some(12));
    let bronze = paint.secondary.unwrap();
    assert_eq!(bronze.id, Some(168));
    assert_eq!(bronze.hex(), "cd7f32");
    assert_eq!(bronze.finish, PaintFinish::Anodized);
    assert!(resolve(4).is_err());
}

#[test]
fn selected_factory_row_is_independent_of_vehicle_type() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, data: &str| {
        std::fs::write(folder.join(file),
            format!("<root><Item><modelName>test</modelName>{data}</Item></root>\0")).unwrap();
    };
    write("carvariations.meta", "<colors><Item><indices>0, 120 66 1 2 12</indices></Item>
        <Item><indices>12 118 66</indices></Item><Item><indices>999 12</indices></Item></colors>");
    let resolve = |choice| resolve_paint(folder, "test", choice, &Default::default(), &Default::default(), None)
        .map(|(p, _)| p);
    for kind in ["CAR", "BIKE", "BOAT", "HELI", "PLANE"] {
        write("vehicles.meta", &format!("<type>VEHICLE_TYPE_{kind}</type>"));
        let first = resolve(PaintChoice::Original).unwrap();
        assert_eq!(first.primary.unwrap().id, Some(0));
        assert_eq!(first.secondary.unwrap().finish, PaintFinish::Chrome);
        assert_eq!(first.pearl, Some(Paint::from_id(66).unwrap().rgb));
        assert_eq!(first.dashboard, Some(Paint::from_id(12).unwrap().rgb));
        let second = resolve(PaintChoice::Factory(2)).unwrap();
        assert_eq!(second.primary.unwrap().finish, PaintFinish::Matte);
        assert_eq!(second.secondary.unwrap().finish, PaintFinish::Brushed);
        assert_eq!(second.pearl, None);
        assert!(resolve(PaintChoice::Factory(3)).is_err());
        let custom = resolve(PaintChoice::Colour([1,2,3])).unwrap();
        assert_eq!(custom.secondary, first.secondary);
        assert_eq!(custom.primary.unwrap().rgb, [1,2,3]);
    }
    write("workshop-paint.meta", "<colors><Item><indices>22 84</indices></Item></colors>");
    assert_eq!(resolve(PaintChoice::Original).unwrap().primary.unwrap().finish, PaintFinish::Worn);
}

/// Resolved paint choices shared by the gallery and embedded conversion.
#[derive(Clone, Default)]
pub struct LocalFinish {
    pub factory_pair: Option<[[u8; 3]; 2]>,
    pub liveries: std::collections::HashMap<usize, String>,
    /// Effective overrides for the second paint sampler. Empty means stock paint.
    pub bindings: std::collections::HashMap<usize, String>,
    pub matte: std::collections::HashSet<usize>,
}

/// A factory flag enables numbered texture changes. It does not enable every
/// texture in a second sampler. Keep unknown and incomplete metadata distinct
/// from a slot explicitly disabled for every factory paint.
fn factory_slots(folder: &Path, model: &str) -> Option<Vec<bool>> {
    let vehicle = model_entry(folder, "vehicles.meta", model)?;
    if !vehicle.findtext("flags", "").split_whitespace().any(|f| f == "FLAG_HAS_LIVERY")
        || !vehicle.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR")
    {
        return None;
    }
    let row = model_entry(folder, "carvariations.meta", model)?;
    let mut enabled: Option<Vec<bool>> = None;
    for colour in row.findall("colors/Item") {
        let flags = colour.findall("liveries/Item");
        if flags.is_empty() { return None; }
        let slots = enabled.get_or_insert_with(|| vec![false; flags.len()]);
        // Outside the common range we can't infer that a slot is disabled.
        slots.truncate(flags.len());
        for (slot, flag) in slots.iter_mut().zip(flags) {
            *slot |= flag.get("value")?.parse::<bool>().ok()?;
        }
    }
    enabled
}

/// Resolve once per drawable, before classifying opaque skins or baking paint.
/// Mod-kit artwork has already been resolved from carcols.meta by convert::mods.
pub fn selected_finish(
    folder: &Path,
    model: &str,
    drawable: &crate::ir::Drawable,
    assets: &std::collections::HashMap<String, crate::ir::Texture>,
    selected: Option<&str>,
) -> LocalFinish {
    let mut finish = local_finish(folder, model, drawable, assets);
    if selected.is_some() || drawable.extras.get("kit_livery").is_some() {
        // A factory overlay baked later must not replace a manual choice or None.
        finish.liveries.clear();
        finish.factory_pair = None;
    }
    let slots = factory_slots(folder, model);
    for (i, shader) in drawable.shaders.iter().enumerate() {
        if !shader.name.as_deref().is_some_and(|s| s.starts_with("vehicle_paint")) { continue; }
        let Some(second) = shader.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler2"))
            .and_then(|p| p.value.get("name")?.as_str()) else { continue };
        if let Some(choice) = crate::convert::mods::kit_layer(drawable, shader).or(selected) {
            finish.bindings.insert(i, choice.to_lowercase());
            continue;
        }
        if let Some(choice) = finish.liveries.get(&i) {
            finish.bindings.insert(i, choice.clone());
            continue;
        }
        let name = second.to_lowercase();
        if let Some((family, number)) = crate::materials::mapping::sign_name(&name) {
            let Some(flags) = slots.as_ref() else { continue };
            if number == 0 || flags.get(number as usize - 1) != Some(&false) { continue; }
            let replacement = flags.iter().enumerate().filter(|(_, enabled)| **enabled)
                .map(|(slot, _)| format!("{family}_sign_{}", slot + 1))
                .find(|key| assets.get(key).is_some_and(|t| !t.mips.is_empty()));
            finish.bindings.insert(i, replacement.unwrap_or_default());
        } else if crate::materials::mapping::generic_v_texture(&name)
            || slots.as_ref().is_some_and(|slots| !slots.contains(&true))
                && shader.params.iter().any(|p| p.name.as_deref() == Some("DirtSampler")
                    && p.value.get("name").and_then(|v| v.as_str()).is_some_and(|s| s.eq_ignore_ascii_case(second)))
        {
            // A mask reused for dirt isn't a factory wrap.
            finish.bindings.insert(i, String::new());
        }
    }
    finish
}

fn single_livery(row: &Element) -> Option<usize> {
    let mut enabled = row.findall("colors/Item/liveries/Item").into_iter().enumerate()
        .filter(|(_, item)| item.get("value") == Some("true"));
    let slot = enabled.next()?.0 + 1;
    enabled.next().is_none().then_some(slot)
}

// A blank first sign can be intentional. Only switch away from the shader's
// default when the car explicitly selects one other sign for one paint.
fn factory_livery(folder: &Path, model: &str) -> Option<usize> {
    let row = model_entry(folder, "carvariations.meta", model)?;
    let slot = single_livery(&row)?;
    if slot == 1 || row.findall("colors/Item").len() != 1 {
        return None;
    }
    let indices = paint_indices(row.find("colors/Item")?);
    COLORS.get(indices.first().copied().flatten()?)?;
    let vehicle = model_entry(folder, "vehicles.meta", model)?;
    (vehicle.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR")
        && vehicle.findtext("flags", "").split_whitespace().any(|f| f == "FLAG_HAS_LIVERY"))
        .then_some(slot)
}

// Palette selector 7 modulates the dashboard texture. A varying or
// missing sixth index is ambiguous, so leave the supplied texture alone.
pub fn dashboard_paint(folder: &Path, model: &str) -> Option<[u8; 3]> {
    let row = model_entry(folder, "carvariations.meta", model)?;
    let mut colours = row.findall("colors/Item").into_iter().map(|item| {
        let id = paint_indices(item).get(5).copied().flatten()?;
        let (r, g, b) = hex_rgb(COLORS.get(id)?);
        Some([r, g, b])
    });
    let first = colours.next()??;
    colours.all(|other| other == Some(first)).then_some(first)
}

pub fn mesh_tint(s: &crate::ir::Shader, secondary: Option<[u8; 3]>, dash: Option<[u8; 3]>) -> Option<[u8; 3]> {
    if secondary_mesh(s) {
        return secondary;
    }
    if s.name.as_deref() == Some("vehicle_mesh") && s.params.iter().any(|p| {
        p.name.as_deref() == Some("matDiffuseColor")
            && p.value.as_nd().is_some_and(|v| v.as_f64_vec().starts_with(&[2., 7., 7.]))
    }) {
        return dash;
    }
    None
}

// Some paint4 packs offer a blank placeholder followed by optional
// stripes. Select a complete, enabled factory combination in source order.
// Preserve authored defaults, explicit Workshop choices and opaque skins.
fn optional_artwork(
    folder: &Path,
    model: &str,
    drawable: &crate::ir::Drawable,
    assets: &std::collections::HashMap<String, crate::ir::Texture>,
) -> Option<LocalFinish> {
    let mut panels = Vec::new();
    for (i, s) in drawable.shaders.iter().enumerate() {
        if s.name.as_deref() != Some("vehicle_paint4") { continue; }
        let param = |key: &str| s.params.iter().find(|p| p.name.as_deref() == Some(key));
        if !param("matDiffuseColor")?.value.as_nd()?.as_f64_vec().starts_with(&[2., 1., 1.]) { continue; }
        let base = param("DiffuseSampler")?.value.get("name")?.as_str()?.to_lowercase();
        if base != "vehicle_generic_smallspecmap" || assets.contains_key(&base) { return None; }
        let sign = param("DiffuseSampler2")?.value.get("name")?.as_str()?.to_lowercase();
        panels.push((i, sign.strip_suffix("_sign_1")?.to_string()));
    }
    let prefix = &panels.first()?.1;
    if panels.iter().any(|(_, p)| p != prefix) { return None; }
    let vehicle = model_entry(folder, "vehicles.meta", model)?;
    if !vehicle.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR")
        || !vehicle.findtext("flags", "").split_whitespace().any(|f| f == "FLAG_HAS_LIVERY") {
        return None;
    }
    let coverage = |tex: &crate::ir::Texture| {
        let data = crate::textures::decode::decode_rgba(tex.mips.first()?, tex.width as usize,
            tex.height as usize, tex.dxgi_format).ok()?.data;
        let alpha = data.chunks_exact(4).map(|p| p[3]);
        Some((alpha.clone().min()?, alpha.max()?))
    };
    let blank = assets.get(&format!("{prefix}_sign_1"))?;
    if blank.width.max(blank.height) > 64 || coverage(blank)? != (0, 0) { return None; }
    let row = model_entry(folder, "carvariations.meta", model)?;
    let items = row.findall("colors/Item");
    if items.len() < 2 { return None; }
    let mut checked = std::collections::HashSet::new();
    for item in items {
        let mut ids = paint_indices(item).into_iter();
        let mut next = || {
            let (r, g, b) = hex_rgb(COLORS.get(ids.next()??)?);
            Some([r, g, b])
        };
        let (Some(primary), Some(secondary)) = (next(), next()) else { continue };
        for (i, flag) in item.findall("liveries/Item").into_iter().enumerate().skip(1) {
            if flag.get("value") != Some("true") || !checked.insert(i) { continue; }
            let name = format!("{prefix}_sign_{}", i + 1);
            let Some(tex) = assets.get(&name) else { continue };
            if tex.width.max(tex.height) > 4096 || !matches!(coverage(tex), Some((0, 255))) { continue; }
            return Some(LocalFinish {
                liveries: panels.iter().map(|(index, _)| (*index, name.clone())).collect(),
                factory_pair: Some([primary, secondary]),
                ..Default::default()
            });
        }
    }
    None
}

pub fn local_finish(
    folder: &Path,
    model: &str,
    drawable: &crate::ir::Drawable,
    assets: &std::collections::HashMap<String, crate::ir::Texture>,
) -> LocalFinish {
    let mut finish = LocalFinish::default();
    let (number, matte) = match local_paint(folder, model) {
        Some(row) => (single_livery(&row), row.findtext("matte", "").trim().to_lowercase()),
        None => match factory_livery(folder, model) {
            Some(slot) => (Some(slot), String::new()),
            None => return optional_artwork(folder, model, drawable, assets).unwrap_or_default(),
        },
    };
    for (i, shader) in drawable.shaders.iter().enumerate() {
        let param = |key: &str| shader.params.iter().find(|p| p.name.as_deref() == Some(key));
        let sampler = |key| param(key)?.value.get("name")?.as_str().map(str::to_lowercase);
        match (shader.name.as_deref(), number) {
            (Some("vehicle_paint3" | "vehicle_paint4"), Some(slot)) if param("matDiffuseColor")
                .and_then(|p| p.value.as_nd())
                .is_some_and(|v| v.as_f64_vec().starts_with(&[2., 1., 1.])) =>
            {
                let Some(second) = sampler("DiffuseSampler2") else { continue };
                let Some(prefix) = second.strip_suffix("_sign_1") else { continue };
                let name = format!("{prefix}_sign_{slot}");
                if assets.get(&name).is_some_and(|t| !t.mips.is_empty()) {
                    finish.liveries.insert(i, name);
                }
            }
            (Some("vehicle_mesh"), _) if !matte.is_empty() && assets.contains_key(&matte)
                && sampler("DiffuseSampler").as_ref() == Some(&matte)
                && !sampler("SpecSampler").is_some_and(|s| assets.contains_key(&s)) =>
            {
                finish.matte.insert(i);
            }
            _ => {}
        }
    }
    finish
}

#[test]
fn livery_bindings_respect_factory_slots_manual_choices_and_kit_artwork() {
    use crate::ir::{Drawable, Shader, ShaderParam, Texture};
    use crate::value::{Dict, Value};
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, body: &str| std::fs::write(folder.join(file),
        format!("<root><Item><modelName>car</modelName>{body}</Item></root>")).unwrap();
    let flag = "<type>VEHICLE_TYPE_CAR</type><flags>FLAG_HAS_LIVERY</flags>";
    let flags = |a, b| write("carvariations.meta", &format!(
        r#"<colors><Item><indices>34 6</indices><liveries><Item value="{a}"/><Item value="{b}"/></liveries></Item>
        <Item><indices>6 6</indices><liveries><Item value="false"/><Item value="false"/></liveries></Item></colors>"#));
    let sampler = |key: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ShaderParam { name: Some(key.into()), value: Value::Dict(fields), ..Default::default() }
    };
    let panel = |name| Shader {
        name: Some("vehicle_paint3".into()),
        params: vec![sampler("DiffuseSampler", "vehicle_generic_smallspecmap"),
                     sampler("DiffuseSampler2", name), sampler("DirtSampler", "black")],
        ..Default::default()
    };
    let mut d = Drawable::default();
    d.shaders = vec![panel("black"), panel("Body_sign_1")];
    let tex = Texture { width: 4, height: 4, dxgi_format: 28,
        mips: vec![[0, 0, 0, 255].repeat(16)].into(), ..Default::default() };
    let assets = ["black", "body_sign_1", "body_sign_2"].into_iter()
        .map(|key| (key.to_string(), tex.clone())).collect();
    let resolve = |d: &Drawable, choice: Option<&str>| selected_finish(folder, "car", d, &assets, choice).bindings;
    flags(false, false);
    assert!(!resolve(&d, None).contains_key(&1)); // no matching vehicle flags
    write("vehicles.meta", flag);
    assert_eq!(resolve(&d, None)[&0], "");
    assert_eq!(resolve(&d, None)[&1], "");
    assert_eq!(resolve(&d, Some("Body_sign_1"))[&1], "body_sign_1");
    flags(false, true);
    assert_eq!(resolve(&d, None)[&1], "body_sign_2");
    assert_eq!(resolve(&d, Some(""))[&1], "");
    flags(true, true);
    assert!(!resolve(&d, None).contains_key(&1));
    d.extras.set("kit_livery", crate::convert::mods::KIT_TEXTURE);
    assert_eq!(resolve(&d, Some(""))[&1], crate::convert::mods::KIT_TEXTURE);
}

#[test]
fn local_finish_requires_one_available_livery_and_respects_supplied_specular() {
    use crate::ir::{Drawable, Shader, ShaderParam, Texture};
    use crate::value::{Dict, NdArray, Value};
    use std::collections::HashMap;
    let dir = tempfile::tempdir().unwrap();
    let set = |first| std::fs::write(dir.path().join("workshop-paint.meta"), format!(
        r#"<root><Item><modelName>car</modelName><colors><Item><indices>105 105</indices>
        <liveries><Item value="{first}"/><Item value="true"/></liveries>
        </Item></colors><matte>Canvas</matte></Item></root>"#
    )).unwrap();
    let sampler = |key: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ShaderParam { name: Some(key.into()), value: Value::Dict(fields), ..Default::default() }
    };
    let mut d = Drawable::default();
    d.shaders.push(Shader {
        name: Some("vehicle_paint3".into()),
        params: vec![sampler("DiffuseSampler2", "Body_sign_1"), ShaderParam {
            name: Some("matDiffuseColor".into()),
            value: Value::Nd(NdArray::from_f32(vec![3], &[2., 1., 1.])),
            ..Default::default()
        }],
        ..Default::default()
    });
    d.shaders.push(Shader {
        name: Some("vehicle_mesh".into()),
        params: vec![sampler("DiffuseSampler", "canvas"), sampler("SpecSampler", "finish")],
        ..Default::default()
    });
    let resolve = |assets: &HashMap<String, Texture>| local_finish(dir.path(), "car", &d, assets);
    let mut assets = HashMap::from([("canvas".into(), Texture::default())]);
    assert!(resolve(&assets).matte.is_empty());
    std::fs::write(dir.path().join("vehicles.meta"),
        "<root><Item><modelName>car</modelName><type>VEHICLE_TYPE_CAR</type><flags>FLAG_HAS_LIVERY</flags></Item></root>").unwrap();
    let factory = |extra: &str| std::fs::write(dir.path().join("carvariations.meta"), format!(
        r#"<root><Item><modelName>other</modelName></Item><Item><modelName>car</modelName>
        <colors><Item><indices>141 64 63 0</indices><liveries>
        <Item value="false"/><Item value="false"/><Item value="false"/><Item value="true"/><Item value="false"/>
        </liveries></Item>{extra}</colors></Item></root>"#
    )).unwrap();
    factory("");
    assert!(resolve(&assets).liveries.is_empty());
    assets.insert("body_sign_4".into(), Texture { mips: vec![vec![255; 4]].into(), ..Default::default() });
    assert_eq!(resolve(&assets).liveries[&0], "body_sign_4");
    factory("<Item><indices>0 1</indices></Item>");
    assert!(resolve(&assets).liveries.is_empty());
    factory("");
    // A local selection takes precedence even when its artwork is absent.
    set(false);
    assert!(resolve(&assets).liveries.is_empty());
    assets.insert("body_sign_2".into(), Texture { mips: vec![vec![255; 4]].into(), ..Default::default() });
    let choices = resolve(&assets);
    assert_eq!(choices.liveries[&0], "body_sign_2");
    assert!(choices.matte.contains(&1));
    assets.insert("finish".into(), Texture::default());
    assert!(resolve(&assets).matte.is_empty());
    set(true);
    assert!(resolve(&assets).liveries.is_empty());
}

#[test]
fn blank_paint4_selects_a_matching_pair_and_respects_palette_slots() {
    use crate::ir::{Drawable, Shader, ShaderParam, Texture};
    use crate::value::{Dict, NdArray, Value};
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, data: &str| std::fs::write(folder.join(file),
        format!("<root><Item><modelName>car</modelName>{data}</Item></root>")).unwrap();
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type><flags>FLAG_HAS_LIVERY</flags>");
    let rows = |id| format!(r#"<colors><Item><indices>0 1 0 5 111 2</indices></Item>
        <Item><indices>27 18 0 5 111 {id}</indices><liveries>
        <Item value="true"/><Item value="true"/></liveries></Item></colors>"#);
    write("carvariations.meta", &rows(2));
    let sampler = |key: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ShaderParam { name: Some(key.into()), value: Value::Dict(fields), ..Default::default() }
    };
    let selector = |id| ShaderParam {
        name: Some("matDiffuseColor".into()),
        value: Value::Nd(NdArray::from_f32(vec![3], &[2., id, id])),
        ..Default::default()
    };
    let mut d = Drawable::default();
    d.shaders.push(Shader {
        name: Some("vehicle_paint4".into()),
        params: vec![sampler("DiffuseSampler", "vehicle_generic_smallspecmap"),
            sampler("DiffuseSampler2", "Car_sign_1"), selector(1.)],
        ..Default::default()
    });
    let image = |alpha| Texture { width: 2, height: 1, dxgi_format: 28,
        mips: vec![vec![0, 0, 0, 0, 255, 255, 255, alpha]].into(), ..Default::default() };
    let mut assets = std::collections::HashMap::from([("car_sign_1".into(), image(0))]);
    assert!(local_finish(folder, "car", &d, &assets).liveries.is_empty());
    assets.insert("car_sign_2".into(), image(255));
    let choice = local_finish(folder, "car", &d, &assets);
    assert_eq!(choice.factory_pair, Some([[192, 14, 26], [140, 144, 149]]));
    assert_eq!(choice.liveries[&0], "car_sign_2");
    let resolve = |row, selected| resolve_paint(folder, "car", PaintChoice::Factory(row), &d, &assets, selected).unwrap().1;
    assert!(!resolve(1, None).bindings.contains_key(&0));
    let second = resolve(2, None);
    assert_eq!(second.bindings[&0], "car_sign_2");
    assert_eq!(second.bindings, second.liveries);
    assert_eq!(resolve(2, Some("")).bindings[&0], "");
    let stock = selected_finish(folder, "car", &d, &assets, Some(""));
    assert!(stock.liveries.is_empty() && stock.factory_pair.is_none());
    assert_eq!(stock.bindings[&0], "");
    assets.insert("car_sign_1".into(), image(1));
    assert!(local_finish(folder, "car", &d, &assets).liveries.is_empty());
    let dash = dashboard_paint(folder, "car");
    let mesh = |id| Shader { name: Some("vehicle_mesh".into()), params: vec![selector(id)], ..Default::default() };
    assert_eq!(mesh_tint(&mesh(7.), None, dash), Some([50, 56, 61]));
    assert_eq!(mesh_tint(&mesh(6.), None, dash), None);
    write("carvariations.meta", &rows(0));
    assert_eq!(dashboard_paint(folder, "car"), None);
}

/// Resolve a fixed sixth paint without guessing between factory variants.
/// A local change to just the body paint leaves the factory trim intact.
pub(crate) fn trim_light_colour(folder: &Path, model: &str) -> Option<[u8; 3]> {
    let variation = local_paint(folder, model)
        .filter(|v| v.find("colors/Item").is_some_and(|row| paint_indices(row).len() >= 6))
        .or_else(|| model_entry(folder, "carvariations.meta", model))?;
    let mut colour = None;
    for row in variation.findall("colors/Item") {
        let id = paint_indices(row).get(5).copied().flatten()?;
        let (r, g, b) = hex_rgb(COLORS.get(id)?);
        if colour.replace([r, g, b]).is_some_and(|old| old != [r, g, b]) {
            return None;
        }
    }
    colour
}

#[test]
fn trim_lamps_require_an_unambiguous_sixth_paint() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, rows: &[&str]| {
        let items: String = rows.iter().map(|row| format!("<Item><indices>{row}</indices></Item>")).collect();
        std::fs::write(folder.join(file),
            format!("<root><Item><modelName>car</modelName><colors>{items}</colors></Item></root>")).unwrap();
    };
    let get = || trim_light_colour(folder, "car");
    let factory = "carvariations.meta";
    let red = "70 37 0 88 10 35";
    let pink = "70,37,0,88,35,135";
    for invalid in ["0 0", "0 0 0 0 0 -1", "0 0 0 0 0 999", pink] {
        write(factory, &[red, invalid]);
        assert_eq!(get(), None);
    }
    write(factory, &[red, "2 3 4 5 6 35"]);
    write("workshop-paint.meta", &["1 2"]);
    assert_eq!(get(), Some([0xb6, 0x0f, 0x25]));
    write("workshop-paint.meta", &[pink]);
    assert_eq!(get(), Some([0xf2, 0x1f, 0x99]));
}

fn fixed_colours(folder: &Path, model: &str) -> Option<[Option<[u8; 3]>; 3]> {
    let variation = paint_variation(folder, model)?;
    let items = variation.findall("colors/Item");
    if items.len() != 1 {
        return None;
    }
    let ids = paint_indices(items[0]);
    Some([0, 1, 2].map(|slot| {
        let id = ids.get(slot).copied().flatten()?;
        let (r, g, b) = hex_rgb(COLORS.get(id)?);
        Some([r, g, b])
    }))
}

fn fixed_paints(folder: &Path, model: &str) -> Option<[Option<[u8; 3]>; 2]> {
    let [primary, secondary, _] = fixed_colours(folder, model)?;
    Some([primary, secondary])
}

/// Only a fixed car variation can supply an unambiguous pearl. Preserve
/// the base and secondary slots, including a valid black primary (ID 0).
pub fn car_pearl(folder: &Path, model: &str) -> Option<[u8; 3]> {
    let [Some(base), _, Some(pearl)] = fixed_colours(folder, model)? else { return None };
    (base != pearl && model_entry(folder, "vehicles.meta", model)
        .is_some_and(|row| row.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR")))
        .then_some(pearl)
}

#[derive(Clone, Copy, Debug)]
pub struct PearlFinish {
    pub colour: [u8; 3],
    pub reflectivity: f32,
    pub roughness: f32,
}

pub fn pearl_finish(shader: &crate::ir::Shader, colour: Option<[u8; 3]>) -> Option<PearlFinish> {
    let colour = colour?;
    let get = |key: &str| shader.params.iter().find(|p| p.name.as_deref() == Some(key))?
        .value.as_nd().map(|v| v.as_f64_vec());
    if !shader.name.as_deref()?.starts_with("vehicle_paint")
        || !get("matDiffuseColor")?.starts_with(&[2., 1., 1.]) {
        return None;
    }
    let positive = |name| get(name)?.first().copied().filter(|v| v.is_finite() && *v > 0.);
    let reflectivity = positive("reflectivePower")?.min(1.) as f32;
    let falloff = positive("specularFalloffMult")? as f32;
    Some(PearlFinish { colour, reflectivity, roughness: (2. / (falloff + 2.)).sqrt() })
}

/// Some plastic trim selects the primary colour on vehicle_mesh with a
/// shared spec map in the diffuse slot. A supplied texture takes precedence.
pub fn plain_primary_trim(s: &crate::ir::Shader, supplied: impl FnOnce(&str) -> bool) -> bool {
    const PLACEHOLDER: &str = "vehicle_generic_smallspecmap";
    s.name.as_deref() == Some("vehicle_mesh")
        && s.params.iter().any(|p| {
            p.name.as_deref() == Some("matDiffuseColor")
                && p.value.as_nd().is_some_and(|v| v.as_f64_vec().starts_with(&[2., 1., 1.]))
        })
        && s.params.iter().any(|p| {
            p.name.as_deref() == Some("DiffuseSampler")
                && p.value.get("name").and_then(|v| v.as_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(PLACEHOLDER))
        })
        && !supplied(PLACEHOLDER)
}

/// A secondary-colour mesh modulates the diffuse texture, including
/// fabric grain. Do not infer a tint from the texture name or brightness.
pub fn secondary_mesh(s: &crate::ir::Shader) -> bool {
    matches!(s.name.as_deref(), Some("vehicle_mesh" | "vehicle_tire")) && s.params.iter().any(|p| {
        p.name.as_deref() == Some("matDiffuseColor")
            && p.value.as_nd().is_some_and(|v| v.as_f64_vec().starts_with(&[2., 2., 2.]))
    })
}

/// A flat, texture-driven lining can be drawn on the reverse of a body panel.
/// Keep painted trim, reflective hardware and any authored detail intact.
pub fn plain_panel_backing(
    s: &crate::ir::Shader,
    assets: &std::collections::HashMap<String, crate::ir::Texture>,
) -> bool {
    use crate::materials::mapping::{mesh_selector, mesh_texture, mesh_trim_finish, texture_driven, uniform_pixel, TrimFinish};
    if !matches!(s.name.as_deref(), Some("vehicle_mesh" | "vehicle_tire"))
        || !mesh_selector(s).is_some_and(|v| texture_driven(&v))
        || mesh_texture(s, "DiffuseSampler2").is_some()
        || matches!(mesh_trim_finish(s, |k| assets.get(k)), Some(TrimFinish::Chrome | TrimFinish::Calibrated(_)))
    {
        return false;
    }
    let Some(name) = mesh_texture(s, "DiffuseSampler") else { return false };
    match assets.get(&name.to_lowercase()) {
        Some(t) => uniform_pixel(t).is_some(),
        None => crate::textures::solid::solid_colour(name).is_some(),
    }
}

pub fn tint_secondary(data: &mut [u8], tint: [u8; 3]) {
    for pixel in data.chunks_exact_mut(4) {
        for (v, c) in pixel.iter_mut().zip(tint) {
            *v = ((*v as u16 * c as u16 + 127) / 255) as u8;
        }
    }
}

#[test]
fn tint_preserves_fabric_detail_and_alpha() {
    let mut data = [126, 124, 126, 255, 255, 255, 255, 41];
    tint_secondary(&mut data, [192, 14, 26]);
    assert_eq!(data, [95, 7, 13, 255, 192, 14, 26, 41]);
}

/// Some vehicles use vehicle_tire for both rubber and smooth hardware.
/// Only estimate reflections for the flat-normal material if the actual
/// sidewall is separate. Preserve the diffuse map, even when it is black.
pub fn wheel_reflection(s: &crate::ir::Shader, shaders: &[crate::ir::Shader]) -> Option<f32> {
    use crate::ir::Shader;
    let uses = |shader: &Shader, key: &str, name: &str| shader.params.iter().any(|p| {
        p.name.as_deref() == Some(key)
            && p.value.get("name").and_then(|v| v.as_str()).is_some_and(|n| n.eq_ignore_ascii_case(name))
    });
    if s.name.as_deref() != Some("vehicle_tire")
        || !uses(s, "BumpSampler", "blanknormal")
        || !uses(s, "SpecSampler", "vehicle_generic_smallspecmap")
        || !shaders.iter().any(|other| other.name == s.name && uses(other, "SpecSampler", "vehicle_generic_tyrewall_spec"))
    {
        return None;
    }
    let power = s.params.iter().find(|p| p.name.as_deref() == Some("reflectivePower"))?
        .value.as_nd()?.as_f64_vec().first().copied()?;
    (power.is_finite() && power > 0.).then_some(power.min(1.) as f32)
}

pub fn fixed_car_paints(folder: &Path, model: &str) -> [Option<[u8; 3]>; 2] {
    if model_entry(folder, "vehicles.meta", model)
        .is_some_and(|row| py_strip(&row.findtext("type", "")).eq_ignore_ascii_case("VEHICLE_TYPE_CAR"))
    {
        return fixed_paints(folder, model).unwrap_or_default();
    }
    [None; 2]
}

/// Read a single authored car primary or watercraft secondary colour (RGB tuple).
pub fn single_car_paint(folder: &Path, model: &str, boat_secondary: bool) -> Option<(u8, u8, u8)> {
    let [r, g, b] = if boat_secondary {
        if !watercraft(folder, model, &[]) {
            return None;
        }
        fixed_paints(folder, model)?[1]?
    } else {
        fixed_car_paints(folder, model)[0]?
    };
    Some((r, g, b))
}

#[test]
fn fixed_car_paint_uses_both_slots_only_for_a_single_variation() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let write = |file: &str, data: &str| {
        std::fs::write(
            folder.join(file),
            format!("<root><Item><modelName>car</modelName>{data}</Item></root>"),
        )
        .unwrap()
    };
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type>");
    let colors = |ids: &str| format!("<Item><indices>{ids}</indices></Item>");
    let set = |rows: String| write("carvariations.meta", &format!("<colors>{rows}</colors>"));
    set(colors("0, 18 111 64"));
    assert_eq!(
        fixed_car_paints(folder, "car"),
        [Some([13, 17, 22]), Some([140, 144, 149])]
    );
    set(colors("000 027 027 131"));
    assert_eq!(car_pearl(folder, "car"), Some([192, 14, 26]));
    assert_eq!(fixed_car_paints(folder, "car"), [Some([13, 17, 22]), Some([192, 14, 26])]);
    set(colors("0 27 0"));
    assert_eq!(car_pearl(folder, "car"), None);
    set(colors("0 27 27") + &colors("0 27 111"));
    assert_eq!(car_pearl(folder, "car"), None);
    set(colors("0 999"));
    assert_eq!(fixed_car_paints(folder, "car"), [Some([13, 17, 22]), None]);
    set(colors("0 18") + &colors("1 2"));
    assert_eq!(fixed_car_paints(folder, "car"), [None; 2]);
    assert_eq!(fixed_paints(folder, "car").unwrap_or_default(), [None; 2]);
    set(colors("0 18"));
    write("vehicles.meta", "<type>VEHICLE_TYPE_HELI</type>");
    assert_eq!(fixed_paints(folder, "car").unwrap_or_default(),
        [Some([13, 17, 22]), Some([140, 144, 149])]);
    let local = |ids: &str| write("workshop-paint.meta", &format!("<colors>{}</colors>", colors(ids)));
    local("1 999");
    assert_eq!(paints(folder, "car", None, &[]), ("0d1116".into(), "8c9095".into()));
    local("18 0");
    assert_eq!(paints(folder, "car", None, &[]), ("8c9095".into(), "0d1116".into()));
    assert_eq!(fixed_paints(folder, "car").unwrap_or_default(),
        [Some([140, 144, 149]), Some([13, 17, 22])]);
    write("vehicles.meta", "<type>VEHICLE_TYPE_BOAT</type>");
    assert_eq!(fixed_car_paints(folder, "car"), [None; 2]);
}

/// Use the same automatic factory row for callers that only need swatches.
pub fn paints(
    folder: &Path,
    model: &str,
    override_: Option<&str>,
    bones: &[String],
) -> (String, String) {
    if let Some(o) = override_.filter(|o| !o.is_empty()) {
        let (p, s) = o.split_once(',').unwrap_or((o, ""));
        return (
            p.to_string(),
            if s.is_empty() {
                p.to_string()
            } else {
                s.to_string()
            },
        );
    }
    if let Some(row) = factory_palette(folder, model).automatic(folder, model) {
        // Raw swatch callers expect the palette colour. Only the resolved
        // material uses white as the reflection base for native chrome.
        let swatch = |p: Paint| p.id.map_or_else(|| p.hex(), |id| COLORS[id].to_owned());
        return (swatch(row.primary), swatch(row.secondary));
    }
    if aircraft(folder, model, bones) {
        ("aaaeb1".into(), "aaaeb1".into())
    } else {
        ("A31B21".into(), "A31B21".into())
    }
}

#[test]
fn gallery_uses_a_visible_factory_pair_without_changing_fixed_paint() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path();
    let write = |file: &str, data: &str| {
        std::fs::write(folder.join(file),
            format!("<root><Item><modelName>test</modelName>{data}</Item></root>")).unwrap();
    };
    let colors = |ids: &[&str]| {
        let rows: String = ids.iter().map(|id| format!("<Item><indices>{id}</indices></Item>")).collect();
        write("carvariations.meta", &format!("<colors>{rows}</colors>"));
    };
    let check = |a: usize, b: usize| {
        assert_eq!(paints(folder, "test", None, &[]), (COLORS[a].into(), COLORS[b].into()));
        let (resolved, _) = resolve_paint(folder, "test", PaintChoice::Original,
            &Default::default(), &Default::default(), None).unwrap();
        assert_eq!(resolved.primary.unwrap().id, Some(a));
        assert_eq!(resolved.secondary.unwrap().id, Some(b));
    };
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type>");
    colors(&["0 0", "2 2", "29 5", "112 0"]);
    check(29, 5);
    assert_eq!(fixed_car_paints(folder, "test"), [None; 2]);
    colors(&["147 27", "5 0"]);
    check(5, 0);
    colors(&["0 0", "1 1"]);
    check(0, 0);
    colors(&["0 27"]);
    check(0, 27);
    colors(&["29 5", "112 0"]);
    check(29, 5);
    colors(&["0 0", "29 5"]);
    write("vehicles.meta", "<type>VEHICLE_TYPE_HELI</type>");
    check(0, 0);
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type>");
    write("workshop-paint.meta", "<colors><Item><indices>0 27</indices></Item></colors>");
    check(0, 27);
}

#[test]
fn automatic_paint_keeps_chrome_and_livery_slots_and_respects_manual_row_one() {
    use crate::ir::{Drawable, Shader, ShaderParam};
    use crate::value::{Dict, NdArray, Value};
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path();
    let write = |file: &str, body: &str| std::fs::write(folder.join(file),
        format!("<root><Item><modelName>test</modelName>{body}</Item></root>")).unwrap();
    write("vehicles.meta", "<type>VEHICLE_TYPE_CAR</type><flags>FLAG_HAS_LIVERY</flags>");
    let row = |indices, enabled| format!(r#"<Item><indices>{indices}</indices>
        <liveries><Item value="{enabled}"/></liveries></Item>"#);
    let set = |rows: String| write("carvariations.meta", &format!("<colors>{rows}</colors>"));
    let mut d = Drawable::default();
    for name in ["test_sign_1", "test_sign_11"] {
        let mut sampler = Dict::new();
        sampler.set("name", name);
        d.shaders.push(Shader {
            name: Some("vehicle_paint3".into()),
            params: vec![
                ShaderParam { name: Some("DiffuseSampler2".into()), value: Value::Dict(sampler), ..Default::default() },
                ShaderParam { name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &[2., 1., 1.])), ..Default::default() },
            ],
            ..Default::default()
        });
    }
    let resolve = |choice, selected| resolve_paint(folder, "test", choice, &d, &Default::default(), selected).unwrap();
    let rows = row("0 120 0 0 1 27", false) + &row("112 0", false) + &row("4 120", true);
    set(rows.clone());
    assert_eq!(resolve(PaintChoice::Original, None).0.row, Some(1));
    set(rows + &row("73 120 74 0 1 62", false));
    let (auto, finish) = resolve(PaintChoice::Original, None);
    assert_eq!(auto.row, Some(4));
    assert_eq!(auto.primary.unwrap().id, Some(73));
    assert_eq!(auto.secondary.unwrap().finish, PaintFinish::Chrome);
    assert_eq!(auto.pearl, Some(Paint::from_id(74).unwrap().rgb));
    assert_eq!(auto.dashboard, Some(Paint::from_id(62).unwrap().rgb));
    assert_eq!(finish.bindings[&0], "");
    assert!(!finish.bindings.contains_key(&1)); // Outside the declared flag range.
    assert_eq!(resolve(PaintChoice::Original, Some("")).1.bindings[&1], "");
    assert_eq!(resolve(PaintChoice::Factory(1), None).0.primary.unwrap().id, Some(0));
    assert_eq!(resolve(PaintChoice::Factory(2), None).0.secondary.unwrap().id, Some(0));
    assert_eq!(resolve(PaintChoice::Unlocked, None).0.row, Some(1));
    assert_eq!(resolve(PaintChoice::Colour([1, 2, 3]), None).0.primary.unwrap().rgb, [1, 2, 3]);
    set(row("0 0", false) + &row("112 120", false));
    assert_eq!(resolve(PaintChoice::Original, None).0.row, Some(1));
}
