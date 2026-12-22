//! Port of rageconv/gta5/: GTA V (Legacy PC and Enhanced/gen9) resource readers mapping to crate::ir.
//!
//! Entry points: `read_yft(path)` -> `Gta5Fragment`, `read_ytd(path)` -> `Gta5TextureDictionary`.
pub mod bounds;
pub mod drawable;
pub mod fragment;
pub mod names;
pub mod reader;
pub mod texture;

use crate::container::rsc7::Rsc7;
use crate::ir::{Fragment, Texture};
use crate::pyobj::ToValue;
use crate::value::{Dict, Obj, Value};
use reader::{RResult, Res};
use std::path::Path;

/// Mod authors sometimes use runs of dashes as section dividers in XML
/// comments. Blank the dashes in invalid comment bodies only, retaining
/// element values, line numbers and the original file.
pub fn meta_xml(xml: &str) -> std::borrow::Cow<'_, str> {
    use std::{borrow::Cow, sync::LazyLock};
    static BLOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?s)<!\[CDATA\[.*?\]\]>|<\?.*?\?>|<!--(.*?)-->").unwrap()
    });
    let mut output = Cow::Borrowed(xml);
    if xml.contains("<!--") {
        for body in BLOCK.captures_iter(xml).filter_map(|c| c.get(1)) {
            let text = body.as_str();
            if text.contains("--") || text.ends_with('-') {
                output.to_mut().replace_range(body.range(), &text.replace('-', " "));
            }
        }
    }
    output
}

#[test]
fn meta_dividers_keep_fields_and_do_not_reveal_commented_out_items() {
    let xml = "<root>\r\n  <!----------->\r\n<modelName>a--b</modelName>\
               <!-- -- <Item/> -- -->\n<value><![CDATA[<!----------->]]></value></root>";
    let clean = meta_xml(xml);
    assert_eq!(clean.lines().count(), xml.lines().count());
    let doc = roxmltree::Document::parse(&clean).unwrap();
    let field = |key: &str| doc.descendants().find(|n| n.has_tag_name(key));
    assert_eq!(field("modelName").unwrap().text(), Some("a--b"));
    assert_eq!(field("value").unwrap().text(), Some("<!----------->"));
    assert!(field("Item").is_none());
    assert!(roxmltree::Document::parse(&meta_xml("<root><!--broken</root>")).is_err());
    assert!(roxmltree::Document::parse(&meta_xml("<root><item></root>")).is_err());
}

pub const YFT_GEN9: u32 = 171;
pub const YFT_LEGACY: u32 = 162;
pub const YTD_GEN9: u32 = 5;
pub const YTD_LEGACY: u32 = 13;

fn load(src: &Path) -> RResult<Rsc7> {
    let data = std::fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    Rsc7::parse(&data)
}

#[derive(Clone, Debug)]
pub struct Gta5Fragment {
    pub rsc: Rsc7,
    /// virtual/physical bytes and coverage claims (the Python memo `cache` is not kept)
    pub res: Res,
    pub fragment: Fragment,
    pub warnings: Vec<String>,
}

impl Gta5Fragment {
    pub fn gen9(&self) -> bool {
        self.rsc.version == YFT_GEN9
    }
}

impl ToValue for Gta5Fragment {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("rsc", self.rsc.to_value());
        d.set("res", self.res.to_value());
        d.set("fragment", self.fragment.to_value());
        d.set(
            "warnings",
            Value::List(
                self.warnings
                    .iter()
                    .map(|w| Value::Str(w.clone()))
                    .collect(),
            ),
        );
        Value::Obj(Box::new(Obj {
            class: "Gta5Fragment".into(),
            fields: d,
        }))
    }
}

#[derive(Clone, Debug)]
pub struct Gta5TextureDictionary {
    pub rsc: Rsc7,
    pub res: Res,
    pub textures: Vec<Option<Texture>>,
    pub hashes: Vec<u32>,
    pub raw: Dict,
}

impl ToValue for Gta5TextureDictionary {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("rsc", self.rsc.to_value());
        d.set("res", self.res.to_value());
        d.set(
            "textures",
            Value::List(
                self.textures
                    .iter()
                    .map(|t| t.as_ref().map(|t| t.to_value()).unwrap_or(Value::None))
                    .collect(),
            ),
        );
        d.set(
            "hashes",
            Value::List(self.hashes.iter().map(|&h| Value::Int(h as i128)).collect()),
        );
        d.set("raw", Value::Dict(self.raw.clone()));
        Value::Obj(Box::new(Obj {
            class: "Gta5TextureDictionary".into(),
            fields: d,
        }))
    }
}

pub fn read_yft(src: impl AsRef<Path>) -> RResult<Gta5Fragment> {
    read_yft_bytes(
        &std::fs::read(src.as_ref()).map_err(|e| format!("{}: {e}", src.as_ref().display()))?,
    )
}

pub fn read_yft_bytes(data: &[u8]) -> RResult<Gta5Fragment> {
    let rsc = Rsc7::parse(data)?;
    if rsc.version != YFT_GEN9 && rsc.version != YFT_LEGACY {
        return Err(format!("unsupported yft version {}", rsc.version));
    }
    let res = Res::new(rsc.r#virtual.clone(), rsc.physical.clone());
    let (frag, ctx) = fragment::read_fragment(res, rsc.version == YFT_GEN9, 0x5000_0000)?;
    Ok(Gta5Fragment {
        rsc,
        res: ctx.res,
        fragment: frag,
        warnings: ctx.warnings,
    })
}

pub fn read_ytd(src: impl AsRef<Path>) -> RResult<Gta5TextureDictionary> {
    let rsc = load(src.as_ref())?;
    if rsc.version != YTD_GEN9 && rsc.version != YTD_LEGACY {
        return Err(format!("unsupported ytd version {}", rsc.version));
    }
    let res = Res::new(rsc.r#virtual.clone(), rsc.physical.clone());
    let mut ctx = drawable::Ctx::new(res, rsc.version == YTD_GEN9);
    let d = texture::read_texture_dictionary(&mut ctx, 0x5000_0000, rsc.version == YTD_GEN9)?;
    Ok(Gta5TextureDictionary {
        rsc,
        res: ctx.res,
        textures: d.textures,
        hashes: d.hashes,
        raw: d.raw,
    })
}
