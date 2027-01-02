//! Native full-colour wraps and paint-through decals on secondary UVs.
//! The body owns the layout and the master owns the selectable part and
//! feature. Never reuse a stock part ID or replace a stock texture.
use super::*;
mod mask;
mod mips;
mod runner;
mod texture;
pub(super) use mask::supported;
pub(super) use texture::opaque_bc3;

// Auto only upgrades an explicitly chosen skin. Leave stock, disabled,
// Fixed and Paintable choices alone, including their original saved JSON.
pub(super) fn automatic(root: &Path, selection: &mods::Selection) -> bool {
    selection
        .get("WORKSHOP_LIVERY")
        .is_some_and(|s| !s.is_empty())
        && !selection.contains_key("WORKSHOP_LIVERY_MODE")
        && root
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .is_some_and(runner::available)
}

const LAYOUT: u32 = 0xb07176ab;
const FEATURE: u32 = 0x44cc9d8c;
const ARTWORK: u32 = 0x57c88a9c;
const ITEM: u32 = 0x0caef606;
const FAMILY: u32 = 0x78814510;
// Stock full-colour wrap with its built-in, uniform 4x4 coverage map.
// The race #18 layout overrides the underlying paint finish.
const WRAP: u32 = 0xe6a0dd9c;
pub(super) const REFERENCE: &str = "dominator";
const COVERAGE: u64 = 0xaf7fe166c575ae7a;
const PIXELS: &str = "rvr-wrap.bin";
pub(super) const SCRIPT: &str = "vehicle-workshop-liveries.luau";
pub(super) const SCRIPT_HASH: &str = "livery_script_sha256";

struct Ids {
    item: u32,
    shop_item: u32,
    purchase: u32,
    feature: u32,
    shop_feature: u32,
    shop_artwork: u32,
    layout: u32,
    shop_layout: u32,
    key: u64,
    mask: u64,
}
impl Ids {
    fn new(name: &str, sign: &str) -> Result<Self> {
        if sign.len() > 128
            || !sign
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || rageconv::materials::mapping::sign_name(sign).is_none()
        {
            return Err("Invalid native livery name".into());
        }
        let stem = format!("rvc_{name}_{sign}");
        Ok(Self {
            item: j(&stem),
            shop_item: j(&format!("{stem}_custom")),
            purchase: j(&format!("{stem}_purchase")),
            feature: j(&format!("{stem}_feature")),
            shop_feature: j(&format!("{stem}_custom_feature")),
            shop_artwork: j(&format!("{stem}_custom_artwork")),
            layout: j(&format!("{stem}_layout")),
            shop_layout: j(&format!("{stem}_custom_layout")),
            key: texture::key(&stem)?,
            mask: texture::pool_key(&format!("{stem}_mask"), 1)?,
        })
    }
}

fn clone_row(doc: &Doc, ty: u32, len: usize, source: u32, id: u32) -> Result<(usize, Vec<u8>)> {
    if doc.rows(ty, len).any(|(_, r)| u(r, 8) == id) {
        return Err(format!("Duplicate livery record {id:08x}").into());
    }
    let (bi, row) = doc
        .rows(ty, len)
        .find(|(_, r)| u(r, 8) == source)
        .ok_or("Donor lacks the required native wrap layout")?;
    let mut out = row.to_vec();
    put(&mut out, 8, id);
    Ok((bi, out))
}

fn block(doc: &mut Doc, ty: u32) -> usize {
    if let Some(i) = doc.blocks.iter().position(|(t, _)| *t == ty) {
        return i;
    }
    doc.blocks.push((ty, Vec::new()));
    doc.blocks.len() - 1
}

/// A layout's six array pointers are local to its identity file. Copy only
/// these flat arrays, never the source vehicle, rig or stock root entries.
fn transfer(doc: &mut Doc, source: &Doc, id: u32) -> Result<(usize, Vec<u8>)> {
    doc.import_schema(source, LAYOUT, 208)?;
    doc.import_schema(source, 0xfe88b23d, 24)?;
    doc.import_schema(source, 0x825d57ab, 20)?;
    let (_, mut row) = clone_row(source, LAYOUT, 208, WRAP, id)?;
    for (at, ty, stride) in [
        (56, 0xfe88b23d, 24),
        (72, 0x825d57ab, 20),
        (88, 0x825d57ab, 20),
        (104, 0x825d57ab, 20),
        (120, 0x4a, 4),
        (136, 0x21, 4),
    ] {
        let (index, start) = loc(q(&row, at + 8));
        let payload = source
            .blocks
            .get(index)
            .filter(|(t, _)| *t == ty && u(&row, at) == 32)
            .and_then(|(_, data)| data.get(start..start + 32 * stride))
            .ok_or("Invalid wrap paint array")?;
        let target = block(doc, ty);
        set(&mut row, at + 8, doc.append(target, payload, 4));
    }
    Ok((block(doc, LAYOUT), row))
}

fn add_layout(doc: &mut Doc, ids: &Ids, reference: impl FnOnce() -> Result<Doc>) -> Result<()> {
    add_from(doc, ids, WRAP, reference)
}

fn add_from(
    doc: &mut Doc,
    ids: &Ids,
    template: u32,
    reference: impl FnOnce() -> Result<Doc>,
) -> Result<()> {
    if doc.rows(LAYOUT, 208).any(|(_, r)| u(r, 8) == ids.layout) {
        return Err("Duplicate native wrap ID".into());
    }
    let (bi, mut row) = if template != WRAP || doc.rows(LAYOUT, 208).any(|(_, r)| u(r, 8) == WRAP) {
        clone_row(doc, LAYOUT, 208, template, ids.layout)?
    } else {
        transfer(doc, &reference()?, ids.layout)?
    };
    if q(&row, 16) != COVERAGE || q(&row, 24) != 0 || q(&row, 32) == 0 {
        return Err("Unexpected native full-colour wrap layout".into());
    }
    set(&mut row, 32, ids.key);
    let ptr = doc.append(bi, &row, 8);
    doc.root(&[ptr]);
    Ok(())
}

pub(super) struct Prepared {
    cpu: Vec<u8>,
    designs: Vec<(String, mask::Encoded)>,
}

impl Prepared {
    pub(super) fn write(self, folder: &Path) -> Result<(Vec<u8>, String)> {
        let mut manifest = String::from("custom_wrap_layout = 1\n");
        for (index, (sign, mask::Encoded { pixels, tintable })) in
            self.designs.into_iter().enumerate()
        {
            fs::write(folder.join(pixel_file(index)), &pixels)?;
            let key = if index == 0 {
                "selectable_wrap"
            } else {
                "shop_wrap"
            };
            manifest.push_str(&format!("{key} = {sign} {}\n", digest(&pixels)));
            if tintable {
                manifest.push_str(&format!("tintable_wrap = {sign}\n"));
            }
        }
        Ok((self.cpu, manifest))
    }
}

fn pixel_file(index: usize) -> String {
    if index == 0 {
        PIXELS.into()
    } else {
        format!("rvr-wrap-{index}.bin")
    }
}

pub(super) fn prepare(
    cpu: Vec<u8>,
    layout: &Layout,
    name: &str,
    sign: &str,
    files: &[PathBuf],
    reference: impl FnOnce() -> Result<Doc>,
) -> Result<Prepared> {
    let sign = sign.to_ascii_lowercase();
    let ids = Ids::new(name, &sign)?;
    let mut doc = Doc::new(cpu, layout.root, layout.used)?;
    add_layout(&mut doc, &ids, reference)?;
    let family = sign_parts(&sign)?.0;
    let mut art = BTreeMap::new();
    for path in files {
        let ytd = rageconv::gta5::read_ytd(path)?;
        for t in ytd.textures.iter().flatten() {
            let Some(label) = t.name.as_deref() else {
                continue;
            };
            let label = label.to_ascii_lowercase();
            let Ok((prefix, number)) = sign_parts(&label) else {
                continue;
            };
            if prefix != family {
                continue;
            }
            let Some(data) = mask::encode(t)? else {
                continue;
            };
            let key = (label != sign, number, label);
            if art.get(&key).is_some_and(|other| other != &data) {
                return Err("Conflicting livery textures".into());
            }
            art.insert(key, data);
        }
    }
    if !art.keys().any(|k| !k.0) {
        return Err("No matching livery in the source dictionary".into());
    }
    let mut designs = Vec::new();
    for ((extra, _, label), pixels) in art {
        let design = Ids::new(name, &label)?;
        if extra {
            // The paint arrays are immutable and already local to this identity.
            add_from(&mut doc, &design, ids.layout, || {
                Err("Missing private livery layout".into())
            })?;
        }
        designs.push((label, pixels));
    }
    for (label, encoded) in &designs {
        let design = Ids::new(name, label)?;
        if encoded.pixels.len() > texture::SIZE {
            let row = doc
                .blocks
                .iter_mut()
                .filter(|(ty, _)| *ty == LAYOUT)
                .flat_map(|(_, data)| data.chunks_exact_mut(208))
                .find(|r| u(r, 8) == design.layout)
                .ok_or("Missing decal layout")?;
            set(row, 16, design.mask);
        }
        add_shop_layout(&mut doc, &design, encoded.tintable)?;
    }
    doc.flush();
    Ok(Prepared {
        cpu: doc.data,
        designs,
    })
}

// Both layouts share local paint arrays, RGB and coverage. The second
// layout reads the mask from +24. Bits 16/17 select its two channels.
// A stencil leaves the car paint alone and dyes the stripe. For printed
// artwork the swatch shows through clear pixels only.
fn add_shop_layout(doc: &mut Doc, ids: &Ids, tintable: bool) -> Result<()> {
    let (bi, mut row) = clone_row(doc, LAYOUT, 208, ids.layout, ids.shop_layout)?;
    let mask = q(&row, 16);
    set(&mut row, 16, 0);
    set(&mut row, 24, mask);
    put(&mut row, 152, 0);
    put(&mut row, 156, 0x0003_0000);
    put(&mut row, 160, if tintable { 0x0001_0001 } else { 0 });
    let ptr = doc.append(bi, &row, 8);
    doc.root(&[ptr]);
    Ok(())
}

fn sign_parts(sign: &str) -> Result<(&str, u32)> {
    rageconv::materials::mapping::sign_name(sign).ok_or_else(|| "Invalid native livery name".into())
}

// Coastal Auto Care keeps the selected design in CUSTOM_SLOT and equips
// each colour swatch in "livery". Two mode-0 features compete for the same
// layer. Stock full-colour custom designs pair a mode-1 feature with a
// second record that binds the artwork to that feature.
const CUSTOM_SLOT: u32 = 0x46268fee;
const SHOP_ITEM: u32 = 0x6571813f; // Twin Stripe, shop type 11
const SHOP_PURCHASE: u32 = 0x9fd61ece;

#[derive(Clone, Copy, Eq, PartialEq)]
enum ShopLayer {
    Legacy,
    Artwork,
    Stencil,
}

fn register_item(doc: &mut Doc, ids: &Ids, layer: ShopLayer) -> Result<()> {
    if ids.purchase == 0 || doc.rows(ITEM, 72).any(|(_, r)| u(r, 16) == ids.purchase) {
        return Err("Duplicate livery purchase ID".into());
    }
    for (source, src_feature, id, feature_id, slot, purchase) in [
        (
            0x3b64db63,
            0x5a152e46,
            ids.item,
            ids.feature,
            j("livery"),
            0,
        ),
        (
            SHOP_ITEM,
            0x5b71eee4,
            ids.shop_item,
            ids.shop_feature,
            CUSTOM_SLOT,
            ids.purchase,
        ),
    ] {
        let (item_block, mut item) = clone_row(doc, ITEM, 72, source, id)?;
        let (feature_block, mut feature) = clone_row(doc, FEATURE, 40, 0x5a152e46, feature_id)?;
        if u(&item, 12) != slot
            || doc.ids(&item, 48) != [src_feature]
            || u(&feature, 16) != 0x7db5994b
            || u(&feature, 28) != 0
            || (if slot == CUSTOM_SLOT {
                u(&item, 16) != SHOP_PURCHASE
                    || u(&item, 24) != 0xa0afda74
                    || q(&item, 64) != 1 << 11
            } else {
                q(&item, 64) != 0
            })
        {
            return Err("Unexpected livery slot configuration".into());
        }
        put(&mut item, 16, purchase);
        let mut parts = vec![feature_id];
        if slot == CUSTOM_SLOT && layer == ShopLayer::Artwork {
            // The stock shop artwork record points to its associated
            // layout feature, not to the item or the layout directly.
            let (block, mut art) = clone_row(doc, ARTWORK, 48, 0x67f4ee63, ids.shop_artwork)?;
            if u(&art, 28) != 0x56c24bfe || u(&art, 36) != 1 || u(&art, 40) != 1 {
                return Err("Unexpected native shop artwork binding".into());
            }
            put(&mut art, 28, feature_id);
            let ptr = doc.append(block, &art, 8);
            doc.root(&[ptr]);
            parts.push(ids.shop_artwork);
        }
        if slot == CUSTOM_SLOT && layer != ShopLayer::Legacy {
            put(&mut feature, 16, ids.shop_layout);
            put(&mut feature, 28, 1);
        } else {
            put(&mut feature, 16, ids.layout);
        }
        doc.replace(&mut item, 48, 0x4a, 4, 4, &pack(parts));
        let a = doc.append(item_block, &item, 8);
        let b = doc.append(feature_block, &feature, 8);
        doc.root(&[a, b]);
    }
    Ok(())
}

fn replace_liveries(doc: &mut Doc, name: &str, items: &[u32]) -> Result<()> {
    let (bi, part) = doc
        .rows(FAMILY, 208)
        .find(|(_, r)| q(r, 24) == h(name))
        .ok_or("No private livery family")?;
    let mut family = part.to_vec();
    let mut choices = doc.ids(&family, 40);
    let slot = j("livery");
    let donor: HashSet<_> = doc
        .rows(ITEM, 72)
        .filter(|(_, r)| [slot, CUSTOM_SLOT].contains(&u(r, 12)))
        .map(|(_, r)| u(r, 8))
        .collect();
    choices.retain(|k| !donor.contains(k));
    choices.extend_from_slice(items);
    doc.replace(&mut family, 40, 0x4a, 4, 4, &pack(choices));
    let dest = doc.blocks[bi]
        .1
        .chunks_exact_mut(208)
        .find(|r| q(r, 24) == h(name))
        .ok_or("Lost livery family")?;
    dest.copy_from_slice(&family);
    Ok(())
}

fn filename(name: &str) -> Result<String> {
    let (name, layer) = name
        .strip_suffix(":mask")
        .map_or((name, ""), |n| (n, "-mask"));
    let (name, suffix) = match name.split_once(':') {
        None => (name, String::new()),
        Some((name, key)) if key.len() == 8 && key.bytes().all(|c| c.is_ascii_hexdigit()) => {
            (name, format!("-{key}"))
        }
        _ => return Err("Invalid native livery texture key".into()),
    };
    if !name.ends_with("_gta5")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("Invalid native wrap vehicle name".into());
    }
    Ok(format!("rvr-{name}-wrap{suffix}{layer}.dgtex"))
}

#[derive(Default)]
pub(super) struct Wraps {
    items: BTreeMap<String, String>,
    keys: HashSet<u64>,
}
impl Wraps {
    pub(super) fn register(
        &mut self,
        doc: &mut Doc,
        name: &str,
        folder: &Path,
        ini: &str,
        stage: &Path,
        report: &mut Value,
    ) -> Result<()> {
        let Some(row) = ini
            .lines()
            .find_map(|line| line.strip_prefix("selectable_wrap = "))
        else {
            return Ok(());
        };
        let selected = row
            .split_once(' ')
            .ok_or("Incomplete native livery manifest")?
            .0;
        let expected = sign_parts(selected)?.0;
        // Older installed identities only have an ordinary layout. Do not
        // point them at a missing shop layout when rebuilding another car.
        let layered = ini.lines().any(|line| line == "custom_wrap_layout = 1");
        let extras = ini
            .lines()
            .filter_map(|line| line.strip_prefix("shop_wrap = "));
        let mut rows = Vec::new();
        let mut labels = String::from("{");
        let mut options = Vec::new();
        for (index, line) in std::iter::once(row).chain(extras).enumerate() {
            let (sign, hash) = line
                .split_once(' ')
                .ok_or("Incomplete native livery manifest")?;
            let ids = Ids::new(name, sign)?;
            let (family, number) = sign_parts(sign)?;
            if family != expected {
                return Err("Incompatible native livery family".into());
            }
            let key = if index == 0 {
                name.to_owned()
            } else {
                format!("{name}:{:08x}", ids.item)
            };
            let file = filename(&key)?;
            let path = folder.join(pixel_file(index));
            install::plain(&path)?;
            let pixels = fs::read(path)?;
            if digest(&pixels) != hash || !self.keys.insert(ids.key) {
                return Err("Damaged or conflicting native livery".into());
            }
            let (ink, coverage) = pixels
                .split_at_checked(texture::SIZE)
                .ok_or("Truncated livery")?;
            let stream = texture::stream(ids.key, ink)?;
            if !coverage.is_empty() {
                if !self.keys.insert(ids.mask) {
                    return Err("Conflicting native livery coverage".into());
                }
                let layer = format!("{key}:mask");
                let mask = texture::stream(ids.mask, coverage)?;
                fs::write(stage.join(filename(&layer)?), &mask)?;
                report["livery_textures"][&layer] = json!(digest(&mask));
            }
            let layer = if !layered {
                ShopLayer::Legacy
            } else if ini
                .lines()
                .any(|line| line.strip_prefix("tintable_wrap = ") == Some(sign))
            {
                if coverage.is_empty() {
                    return Err("Missing custom livery stencil".into());
                }
                ShopLayer::Stencil
            } else {
                ShopLayer::Artwork
            };
            register_item(doc, &ids, layer)?;
            fs::write(stage.join(file), &stream)?;
            rows.extend([ids.item, ids.shop_item]);
            let label = format!("{} {number}", family.replace('_', " ").to_ascii_uppercase());
            labels.push_str(&format!(
                "[0x{:08x}]={{0x{:08x},\"{label}\",0x{:08x}}},",
                ids.shop_item, ids.purchase, ids.item
            ));
            report["livery_textures"][&key] = json!(digest(&stream));
            options.push(
                json!({"source":sign,"item":ids.item,"shop_item":ids.shop_item,"layout":ids.layout,
                "texture":format!("{:016x}",ids.key),"purchase":ids.purchase,"label":label}),
            );
        }
        labels.push('}');
        replace_liveries(doc, name, &rows)?;
        self.items.insert(name.to_string(), labels);
        let mut default = options[0].clone();
        default["options"] = Value::Array(options);
        report["records"][name]["livery"] = default;
        Ok(())
    }

    pub(super) fn controller(&self, stage: &Path, report: &mut Value) -> Result<()> {
        if self.items.is_empty() {
            return Ok(());
        }
        let code = vehicle_scripts::render_values(
            include_str!("livery/controller.luau"),
            self.items
                .iter()
                .map(|(name, items)| (name.as_str(), items.clone())),
        )?;
        report[SCRIPT_HASH] = json!(digest(code.as_bytes()));
        fs::write(stage.join(SCRIPT), code)?;
        Ok(())
    }
}

pub(super) fn stage_textures(
    mods: &Path,
    stage: &Path,
    before: &Value,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let next = if stage.join(REPORT).is_file() {
        read_json(&stage.join(REPORT))?
    } else {
        Value::Null
    };
    let old = &before["livery_textures"];
    let new = &next["livery_textures"];
    if old.is_null() && new.is_null() {
        return Ok(());
    }
    let runner = mods.parent().ok_or("No runner directory")?;
    if !new.is_null() && !runner::available(runner) {
        return Err("Native wraps need VISE Textures, Luau and a discoverable vehicle texture pool. Choose Fixed for the original conversion.".into());
    }
    if new
        .as_object()
        .is_some_and(|files| files.keys().any(|k| k.ends_with(":mask")))
        && !runner::masks_available(runner)
    {
        return Err("Native decals need the second vehicle texture pool. Choose Fixed for the original conversion.".into());
    }
    let folder = mods.join("textures");
    install::dir(&folder)?;
    let mut names = std::collections::BTreeSet::new();
    for map in [old, new].into_iter().filter(|v| !v.is_null()) {
        names.extend(map.as_object().ok_or("Invalid texture manifest")?.keys());
    }
    for name in names {
        let file = filename(name)?;
        let live = folder.join(&file);
        if live.try_exists()? {
            install::plain(&live)?;
            if old[name].as_str() != Some(digest(&fs::read(&live)?).as_str()) {
                return Err(format!("{file} changed outside Workshop").into());
            }
            moves.push((live.clone(), stage.join(format!("previous-{file}"))));
        }
        if new.get(name).is_some() {
            moves.push((stage.join(file), live));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn transfer_can_create_absent_layout_blocks_and_schemas() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let all = layouts();
        // Use an identity with no livery blocks as a serialization fixture.
        let read = |d: &Layout| Doc::new(fs::read(vi.join(&d.identity))?, d.root, d.used);
        let blank = &all["rhino"];
        let mut doc = read(blank)?;
        assert!(!doc.blocks.iter().any(|(ty, _)| *ty == LAYOUT));
        let ids = Ids::new("example_gta5", "body_sign_1")?;
        add_layout(&mut doc, &ids, || read(&all[REFERENCE]))?;
        add_shop_layout(&mut doc, &ids, true)?;
        doc.flush();
        let mut out = Doc::new(doc.data, blank.root, 0)?;
        let reference = read(&all[REFERENCE])?;
        let count = u16at(&out.data, 72);
        let (_, row) = out.rows(LAYOUT, 208).next().unwrap();
        assert_eq!(u(row, 8), ids.layout);
        assert_eq!(out.array(row, 56, 24).len(), 32 * 24);
        assert_eq!(out.array(row, 104, 20).len(), 32 * 20);
        let (_, stencil) = out
            .rows(LAYOUT, 208)
            .find(|(_, r)| u(r, 8) == ids.shop_layout)
            .unwrap();
        assert_eq!(u(stencil, 160), 0x0001_0001);
        assert_eq!(q(stencil, 24), q(row, 16));
        for (ty, size) in [(LAYOUT, 208), (0xfe88b23d, 24), (0x825d57ab, 20)] {
            out.import_schema(&reference, ty, size)?;
        }
        out.flush();
        assert_eq!(u16at(&out.data, 72), count);
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn car_identities_keep_their_own_paint_arrays() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let all = layouts();
        let read = |layout: &Layout| {
            Doc::new(
                fs::read(vi.join(&layout.identity))?,
                layout.root,
                layout.used,
            )
        };
        let stock = read(&all[REFERENCE])?;
        let (_, wrap) = stock
            .rows(LAYOUT, 208)
            .find(|(_, r)| u(r, 8) == WRAP)
            .unwrap();
        let mut checked = Vec::new();
        for (name, layout) in &all {
            if !layout.group.starts_with("cars_") || !vi.join(&layout.identity).is_file() {
                continue;
            }
            let mut doc = read(layout)?;
            let ids = Ids::new(&format!("{name}_gta5"), "body_sign_9")?;
            let rows = doc
                .rows(LAYOUT, 208)
                .map(|(_, r)| r.to_vec())
                .collect::<Vec<_>>();
            let roots = u(&doc.blocks[layout.root].1, 40);
            add_layout(&mut doc, &ids, || read(&all[REFERENCE]))?;
            add_shop_layout(&mut doc, &ids, false)?;
            doc.flush();
            let out = Doc::new(doc.data, layout.root, 0)?;
            let root = &out.blocks[layout.root].1;
            assert_eq!(u(root, 40), roots + 2);
            let (bi, off) = loc(q(out.array(root, 40, 8), roots as usize * 8));
            assert_eq!(out.blocks[bi].0, LAYOUT);
            let row = &out.blocks[bi].1[off..off + 208];
            assert_eq!(u(row, 8), ids.layout);
            assert_eq!(q(row, 32), ids.key);
            let (bi, off) = loc(q(out.array(root, 40, 8), (roots as usize + 1) * 8));
            let shop = &out.blocks[bi].1[off..off + 208];
            assert_eq!(u(shop, 8), ids.shop_layout);
            assert_eq!(
                (q(shop, 16), q(shop, 24), q(shop, 32)),
                (0, COVERAGE, ids.key)
            );
            assert_eq!((q(row, 16), q(row, 24)), (COVERAGE, 0));
            assert_eq!(&shop[56..152], &row[56..152]);
            assert_eq!((u(shop, 156), u(shop, 160)), (0x30000, 0));
            for (at, stride) in [(56, 24), (72, 20), (88, 20), (104, 20), (120, 4), (136, 4)] {
                assert_eq!(
                    out.array(row, at, stride),
                    stock.array(wrap, at, stride),
                    "{name}, array at {at}"
                );
            }
            assert!(out
                .rows(LAYOUT, 208)
                .take(rows.len())
                .map(|(_, r)| r)
                .eq(rows.iter().map(Vec::as_slice)));
            checked.push(name.as_str());
        }
        assert!(checked.contains(&"banshee") && checked.contains(&REFERENCE));
        Ok(())
    }
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn coastal_auto_care_uses_the_customizable_slot_and_type_11() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let name = "example_gta5";
        let (bi, mut family) = doc
            .rows(FAMILY, 208)
            .find(|(_, r)| u(r, 8) == j("banshee_base_spec"))
            .map(|(bi, r)| (bi, r.to_vec()))
            .unwrap();
        let stock = doc.ids(&family, 40);
        // IDs observed as Twin Stripe, Wide Stripe, Side Stripe in the shop.
        let stripes = [0x6571813f, 0xdfcbe7d3, 0xcc4cfe84];
        assert!(stripes.iter().all(|n| stock.contains(n)));
        set(&mut family, 24, h(name));
        put(&mut family, 8, j("example_gta5_base_spec"));
        let ptr = doc.append(bi, &family, 8);
        doc.root(&[ptr]);
        let mut parts = vec![];
        let mut shop = vec![];
        for number in 2..=10 {
            let ids = Ids::new(name, &format!("body_sign_{number}"))?;
            let layer = if number == 2 {
                ShopLayer::Stencil
            } else {
                ShopLayer::Artwork
            };
            register_item(&mut doc, &ids, layer)?;
            parts.extend([ids.item, ids.shop_item]);
            shop.push(ids.shop_item);
        }
        replace_liveries(&mut doc, name, &parts)?;
        doc.flush();
        let out = Doc::new(doc.data, 68, 0)?;
        let choices = |key| {
            out.ids(
                out.rows(FAMILY, 208)
                    .find(|(_, r)| q(r, 24) == key)
                    .unwrap()
                    .1,
                40,
            )
        };
        assert_eq!(choices(h("banshee")), stock);
        let actual = choices(h(name));
        assert!(stripes.iter().all(|id| !actual.contains(id)));
        let items: HashMap<_, _> = out.rows(ITEM, 72).map(|(_, i)| (u(i, 8), i)).collect();
        let visible = actual
            .iter()
            .copied()
            .filter(|id| {
                let item = items[id];
                u(item, 12) == CUSTOM_SLOT && q(item, 64) & ((1 << 9) | (1 << 11) | (1 << 16)) != 0
            })
            .collect::<Vec<_>>();
        assert_eq!(visible, shop);
        for pair in parts.chunks_exact(2) {
            let base = items[&pair[0]];
            let custom = items[&pair[1]];
            assert_eq!(u(base, 12), j("livery"));
            assert_eq!(q(base, 64), 0);
            assert_ne!(u(custom, 16), 0);
            let feature = |item: &[u8]| {
                let id = out.ids(item, 48)[0];
                out.rows(FEATURE, 40)
                    .find(|(_, r)| u(r, 8) == id)
                    .unwrap()
                    .1
            };
            assert_ne!(u(feature(base), 16), u(feature(custom), 16));
            assert_eq!(u(feature(base), 28), 0);
            assert_eq!(u(feature(custom), 28), 1);
            let bindings = out.ids(custom, 48);
            if pair[1] == shop[0] {
                assert_eq!(bindings.len(), 1);
                continue;
            }
            assert_eq!(bindings.len(), 2);
            let (_, art) = out
                .rows(ARTWORK, 48)
                .find(|(_, row)| u(row, 8) == bindings[1])
                .unwrap();
            assert_eq!(u(art, 28), bindings[0]);
        }
        Ok(())
    }

    #[test]
    fn generated_controller_streams_without_changing_equipment_or_input() -> Result<()> {
        let stage = tempfile::tempdir()?;
        let mut wraps = Wraps::default();
        wraps.items.insert(
            "example_gta5".into(),
            "{[123]={456,\"Example\",789}}".into(),
        );
        wraps.controller(stage.path(), &mut json!({}))?;
        let script = fs::read_to_string(stage.path().join(SCRIPT))?;
        assert!(!script.contains("VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE"));
        assert!(script.contains("VEHICLE::_PRELOAD_MOD_ITEM_ASSET"));
        assert!(script.contains(&format!("0x{CUSTOM_SLOT:08x}")));
        assert!(script.contains(&format!("0x{SHOP_PURCHASE:08x}")));
        assert!(!script.contains("vise.input"));
        assert!(!script.contains("VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE"));
        Ok(())
    }

    #[test]
    fn livery_parts_and_keys_are_private() -> Result<()> {
        let a = Ids::new("one_gta5", "body_sign_1")?;
        for (name, sign) in [("one_gta5", "body_sign_2"), ("two_gta5", "body_sign_1")] {
            let b = Ids::new(name, sign)?;
            assert_ne!(a.item, b.item);
            assert_ne!(a.feature, b.feature);
            assert_ne!(a.layout, b.layout);
            assert_ne!(a.shop_layout, b.shop_layout);
            assert_ne!(a.shop_artwork, b.shop_artwork);
            assert_ne!(a.key, b.key);
        }
        assert!(filename("../outside_gta5").is_err());
        Ok(())
    }

    #[test]
    fn fallback_retires_only_the_published_wrap() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mods = root.path().join("mods");
        let stage = root.path().join("stage");
        let path = mods.join("textures").join(filename("example_gta5")?);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::create_dir(&stage)?;
        let old = json!({"livery_textures":{"example_gta5":digest(b"owned")}});
        let mut moves = vec![];
        fs::write(&path, b"other")?;
        assert!(stage_textures(&mods, &stage, &old, &mut moves).is_err());
        assert!(moves.is_empty());
        fs::write(&path, b"owned")?;
        stage_textures(&mods, &stage, &old, &mut moves)?;
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].0, path);
        assert!(moves[0].1.starts_with(stage));
        Ok(())
    }
}
