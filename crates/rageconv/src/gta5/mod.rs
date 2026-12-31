//! Port of rageconv/gta5/: GTA V (Legacy PC and Enhanced/gen9) resource readers mapping to crate::ir.
//!
//! Entry points: `read_yft(path)` -> `Gta5Fragment`, `read_ytd(path)` -> `Gta5TextureDictionary`.
pub mod bounds;
pub mod drawable;
pub mod fragment;
mod lamp_names;
pub mod names;
pub mod reader;
pub mod texture;

use crate::container::rsc7::Rsc7;
use crate::ir::{Drawable, Fragment, Texture};
use crate::pyobj::ToValue;
use crate::value::{Dict, Obj, Value};
use reader::{RResult, Res};
use std::path::Path;

/// Keep repaired text alive for the borrowed document. Valid metadata needs
/// only one parse, and only a failed parse triggers closing-tag recovery.
pub struct MetaXml<'a> {
    text: std::borrow::Cow<'a, str>,
    repaired: std::cell::OnceCell<String>,
}

impl<'a> MetaXml<'a> {
    pub fn new(xml: &'a str) -> Self {
        Self { text: clean_comments(xml.trim_end_matches('\0')), repaired: Default::default() }
    }

    pub fn parse(&self) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
        let err = match roxmltree::Document::parse(&self.text) {
            Ok(doc) => return Ok(doc),
            Err(err) => err,
        };
        let Some((clean, count)) = without_extra_closing_tags(&self.text) else {
            return Err(err);
        };
        let doc = roxmltree::Document::parse(self.repaired.get_or_init(|| clean)).map_err(|_| err)?;
        eprintln!("Vehicle metadata repaired in memory. Ignored {count} unmatched closing tag(s).");
        Ok(doc)
    }
}

pub fn meta_xml(xml: &str) -> std::borrow::Cow<'_, str> {
    let meta = MetaXml::new(xml);
    if meta.parse().is_ok() {
        if let Some(clean) = meta.repaired.into_inner() {
            return std::borrow::Cow::Owned(clean);
        }
    }
    meta.text
}

/// Mod authors sometimes use runs of dashes as section dividers in XML
/// comments. Blank the dashes in invalid comment bodies only, retaining
/// element values, line numbers and the original file.
fn clean_comments(xml: &str) -> std::borrow::Cow<'_, str> {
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

// Use XML tokens so markup in comments, CDATA and quoted text is untouched.
// Ignore only closes that don't match the open element. Never invent an
// opener or close an unfinished element. Strict parsing checks the result.
fn without_extra_closing_tags(xml: &str) -> Option<(String, usize)> {
    use quick_xml::{events::Event, Reader};
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().allow_unmatched_ends = true;
    let mut open = Vec::new();
    let mut clean = String::new();
    let mut keep = 0;
    let mut count = 0;
    loop {
        let start = reader.buffer_position() as usize;
        match reader.read_event().ok()? {
            Event::Start(tag) => open.push(tag.name().0.to_owned()),
            Event::End(tag) if open.last().map(String::as_str) == Some(tag.name().0) => {
                open.pop();
            }
            Event::End(_) => {
                clean.push_str(xml.get(keep..start)?);
                keep = reader.buffer_position() as usize;
                count += 1;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if count == 0 || !open.is_empty() { return None; }
    clean.push_str(xml.get(keep..)?);
    Some((clean, count))
}

#[test]
fn extra_metadata_closes_are_ignored_without_swallowing_siblings() {
    let before = r#"<root><part foo=">">車</part><!-- </part> --><![CDATA[</part>]]>"#;
    let after = "<second/><third>ok</third></root>";
    let valid = format!("{before}{after}");
    let extra = "</part>".repeat(10);
    assert_eq!(meta_xml(&format!("{before}{extra}{after}</root>")), valid);
    assert_eq!(meta_xml(&valid), valid);
    let broken = "<root><part></wrong></root>";
    assert_eq!(meta_xml(broken), broken);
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
pub const YDR_GEN9: u32 = 159;
pub const YDR_LEGACY: u32 = 165;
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

pub(crate) fn read_yft_drawable(src: &Path) -> RResult<crate::ir::Drawable> {
    let rsc = load(src)?;
    if !matches!(rsc.version, YFT_GEN9 | YFT_LEGACY) {
        return Err(format!("unsupported yft version {}", rsc.version));
    }
    fragment::main_drawable(Res::new(rsc.r#virtual, rsc.physical), rsc.version == YFT_GEN9)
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
    let (mut frag, ctx) = fragment::read_fragment(res, rsc.version == YFT_GEN9, 0x5000_0000)?;
    if let Some(skeleton) = &mut frag.drawable.skeleton {
        lamp_names::repair(&mut skeleton.bones);
    }
    Ok(Gta5Fragment {
        rsc,
        res: ctx.res,
        fragment: frag,
        warnings: ctx.warnings,
    })
}

/// Reads a loose drawable, such as a mod shop wheel.
pub fn read_ydr(src: impl AsRef<Path>) -> RResult<Drawable> {
    let rsc = load(src.as_ref())?;
    if rsc.version != YDR_GEN9 && rsc.version != YDR_LEGACY {
        return Err(format!("unsupported ydr version {}", rsc.version));
    }
    let res = Res::new(rsc.r#virtual.clone(), rsc.physical.clone());
    let mut ctx = drawable::Ctx::new(res, rsc.version == YDR_GEN9);
    drawable::read_drawable(&mut ctx, 0x5000_0000, false, None)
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
