//! Port of rageconv/gta5/names.py: hash -> name dictionaries for GTA V (gen9) shaders and parameters, from
//! CodeWalker `ShadersGen9Conversion.xml` read at runtime from refs/ (empty when absent). A name is only used
//! when joaat(name) equals the hash found in the binary.
use crate::hashes::joaat;
use std::collections::HashMap;
use std::sync::OnceLock;

pub const XML_REL: &str = "refs/CodeWalker/CodeWalker.Core/ShadersGen9Conversion.xml";

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    pub legacy_name: Option<String>,
    pub kind: String,
    pub index: Option<i64>,
    pub sampler: Option<i64>,
    pub buffer: Option<i64>,
    pub offset: Option<i64>,
    pub length: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct ShaderDef {
    pub name: String,
    pub file_name: Option<String>,
    pub buffer_sizes: Vec<i64>,
    pub params: Vec<ParamDef>,
}

/// ElementTree `findtext(tag)`: text of the first child named `tag` ("" when it has none), None if absent.
fn findtext(n: roxmltree::Node, tag: &str) -> Option<String> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == tag)
        .map(|c| c.text().unwrap_or("").to_string())
}

/// joaat(shader name) -> ShaderDef, in XML order (later duplicates replace earlier ones, as a dict does).
pub fn shader_db() -> &'static HashMap<u32, ShaderDef> {
    &loaded().0
}

fn order() -> &'static Vec<u32> {
    &loaded().1
}

fn loaded() -> &'static (HashMap<u32, ShaderDef>, Vec<u32>) {
    static DB: OnceLock<(HashMap<u32, ShaderDef>, Vec<u32>)> = OnceLock::new();
    DB.get_or_init(load)
}

fn load() -> (HashMap<u32, ShaderDef>, Vec<u32>) {
    let mut out = HashMap::new();
    let mut ord = Vec::new();
    let path = crate::paths::data(XML_REL);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return (out, ord);
    };
    let doc = roxmltree::Document::parse(&text).expect("ShadersGen9Conversion.xml");
    for item in doc
        .root_element()
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "Item")
    {
        let name = findtext(item, "Name")
            .unwrap_or_default()
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let bs = findtext(item, "BufferSizes").unwrap_or_default();
        let file_name = findtext(item, "FileName").filter(|s| !s.is_empty());
        let mut sd = ShaderDef {
            name: name.clone(),
            file_name,
            buffer_sizes: bs.split_whitespace().map(|x| x.parse().unwrap()).collect(),
            params: vec![],
        };
        if let Some(ps) = item
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "Parameters")
        {
            for p in ps
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "Item")
            {
                let gi = |k: &str| p.attribute(k).map(|v| v.trim().parse::<i64>().unwrap());
                sd.params.push(ParamDef {
                    name: p.attribute("name").unwrap_or("").to_string(),
                    legacy_name: p.attribute("old").map(String::from),
                    kind: p.attribute("type").unwrap_or("").to_string(),
                    index: gi("index"),
                    sampler: gi("sampler"),
                    buffer: gi("buffer"),
                    offset: gi("offset"),
                    length: gi("length"),
                });
            }
        }
        let h = joaat(&name);
        if out.insert(h, sd).is_none() {
            ord.push(h);
        }
    }
    (out, ord)
}

/// joaat -> string for every shader name, .sps file name, gen9 and legacy parameter name in the XML.
pub fn name_index() -> &'static HashMap<u32, String> {
    static IDX: OnceLock<HashMap<u32, String>> = OnceLock::new();
    IDX.get_or_init(|| {
        let db = shader_db();
        let mut idx: HashMap<u32, String> = HashMap::new();
        for h in order() {
            let sd = &db[h];
            for s in [Some(&sd.name), sd.file_name.as_ref()]
                .into_iter()
                .flatten()
            {
                if !s.is_empty() {
                    idx.entry(joaat(s)).or_insert_with(|| s.clone());
                }
            }
            for p in &sd.params {
                for s in [Some(&p.name), p.legacy_name.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    if !s.is_empty() && !s.to_lowercase().starts_with("hash_") {
                        idx.entry(joaat(s)).or_insert_with(|| s.clone());
                    }
                }
            }
        }
        idx
    })
}

/// The snow variants of the mesh shader only add two snow maps, which GTA VI has no use for. Without snow they draw what
/// `vehicle_mesh` draws, so they convert under its name. The hash of the shader keeps the original.
pub fn without_snow(name: String) -> String {
    match name.as_str() {
        "vehicle_mesh_enveff" | "vehicle_mesh2_enveff" => "vehicle_mesh".into(),
        _ => name,
    }
}

/// Verified name for a joaat hash (name hashes back to h), else None.
pub fn lookup(h: u32) -> Option<String> {
    // Portable builds carry the verified name table, with no CodeWalker checkout.
    let s = name_index().get(&h).cloned().or_else(|| crate::materials::legacy_names::name(h))?;

    if joaat(&s) == h {
        Some(s)
    } else {
        None
    }
}

#[test]
fn snow_variants_of_the_mesh_shader_are_read_as_the_mesh_shader() {
    for name in ["vehicle_mesh", "vehicle_mesh_enveff", "vehicle_mesh2_enveff"] {
        let found = lookup(joaat(name));
        assert_eq!(found.as_deref(), Some(name));
        assert_eq!(found.map(without_snow).as_deref(), Some("vehicle_mesh"));
    }
    // Paint keeps its number, which says how its layers are used.
    assert_eq!(without_snow("vehicle_paint3_enveff".into()), "vehicle_paint3_enveff");
}
