//! Port of rageconv/preview_style.py: GTA V source variations (vehicles.meta / carvariations.meta) for the
//! showroom and vehicle conversion. rageconv/preview.py is not needed (preview_style does not import it).
//!
//! `model_entry` returns an owned `Element` mirroring the xml.etree.ElementTree API the callers use
//! (`findtext`, `find`, `findall`, `iter`, `get`, children, `text`, `attrib`).
use std::path::Path;

/// Approximate sRGB swatches indexed by GTA V color ID (0..159).
pub const COLORS: [&str; 160] = [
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

/// Python `str.isdecimal()` (ASCII and other Unicode decimal digits; non-empty).
fn is_decimal(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// A local paint choice uses the source variation schema so the gallery and
/// installed vehicle can share a finish without rewriting the imported file.
fn paint_variation(folder: &Path, model: &str) -> Option<Element> {
    model_entry(folder, "workshop-paint.meta", model)
        .filter(|row| {
            let items = row.findall("colors/Item/indices");
            if items.len() != 1 {
                return false;
            }
            let text = items[0].text.as_deref().unwrap_or("").replace(',', " ");
            let mut ids = text.split_whitespace();
            (0..2).all(|_| ids.next().and_then(|s| s.parse::<usize>().ok()).is_some_and(|i| i < COLORS.len()))
        })
        .or_else(|| model_entry(folder, "carvariations.meta", model))
}

fn fixed_paints(folder: &Path, model: &str) -> Option<[Option<[u8; 3]>; 2]> {
    let variation = paint_variation(folder, model)?;
    let items = variation.findall("colors/Item");
    if items.len() != 1 {
        return None;
    }
    let txt = items[0].findtext("indices", "").replace(',', " ");
    let ids: Vec<&str> = txt.split_whitespace().collect();
    Some([0, 1].map(|slot| {
        let id = ids.get(slot).filter(|s| is_decimal(s))?.parse::<usize>().ok()?;
        let (r, g, b) = hex_rgb(COLORS.get(id)?);
        Some([r, g, b])
    }))
}

pub(crate) fn fixed_car_paints(folder: &Path, model: &str) -> [Option<[u8; 3]>; 2] {
    if model_entry(folder, "vehicles.meta", model)
        .is_some_and(|row| py_strip(&row.findtext("type", "")).eq_ignore_ascii_case("VEHICLE_TYPE_CAR"))
    {
        return fixed_paints(folder, model).unwrap_or_default();
    }
    [None; 2]
}

/// Aircraft can use the same two paint selectors as cars. Leave multiple
/// liveries and unrecognised colours to the game.
pub(crate) fn fixed_vehicle_paints(folder: &Path, model: &str, aircraft: bool) -> [Option<[u8; 3]>; 2] {
    if aircraft {
        fixed_paints(folder, model).unwrap_or_default()
    } else {
        fixed_car_paints(folder, model)
    }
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
    set(colors("0 999"));
    assert_eq!(fixed_car_paints(folder, "car"), [Some([13, 17, 22]), None]);
    set(colors("0 18") + &colors("1 2"));
    assert_eq!(fixed_car_paints(folder, "car"), [None; 2]);
    assert_eq!(fixed_vehicle_paints(folder, "car", true), [None; 2]);
    set(colors("0 18"));
    write("vehicles.meta", "<type>VEHICLE_TYPE_HELI</type>");
    assert_eq!(fixed_vehicle_paints(folder, "car", aircraft(folder, "car", &[])),
        [Some([13, 17, 22]), Some([140, 144, 149])]);
    let local = |ids: &str| write("workshop-paint.meta", &format!("<colors>{}</colors>", colors(ids)));
    local("1 999");
    assert_eq!(paints(folder, "car", None, &[]), ("0d1116".into(), "8c9095".into()));
    local("18 0");
    assert_eq!(paints(folder, "car", None, &[]), ("8c9095".into(), "0d1116".into()));
    assert_eq!(fixed_vehicle_paints(folder, "car", true),
        [Some([140, 144, 149]), Some([13, 17, 22])]);
    write("vehicles.meta", "<type>VEHICLE_TYPE_BOAT</type>");
    assert_eq!(fixed_car_paints(folder, "car"), [None; 2]);
}

/// Use a repeatable source pair for the gallery. A near-black first swatch
/// hides panel details in the studio, so look for a clearer factory option
/// on cars only. Fixed paint and conversion use their own selection above.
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
    if let Some(row) = paint_variation(folder, model) {
        let items = row.findall("colors/Item/indices");
        let mut pairs = items.iter().filter_map(|item| {
            let text = item.text.as_deref()?.replace(',', " ");
            let mut parts = text.split_whitespace();
            let primary = *COLORS.get(parts.next()?.parse::<usize>().ok()?)?;
            let secondary = match parts.next() {
                Some(id) => COLORS.get(id.parse::<i64>().ok()? as usize).copied().unwrap_or(primary),
                None => primary,
            };
            Some((primary, secondary))
        });
        if let Some(first) = pairs.next() {
            let peak = |hex: &str| {
                let (r, g, b) = hex_rgb(hex);
                r.max(g).max(b)
            };
            let (primary, secondary) = if peak(first.0) <= 40
                && !aircraft(folder, model, bones)
                && !motorcycle(folder, model, bones)
                && !watercraft(folder, model, bones)
            {
                pairs.find(|pair| peak(pair.0) >= 96).unwrap_or(first)
            } else {
                first
            };
            return (primary.into(), secondary.into());
        }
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
