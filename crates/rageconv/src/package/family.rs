//! Copy the native component family while filtering optional donor body panels.
use super::*;
use super::family_graph::{mount_components, BODY_LINK, MOUNT, OPTIONS, SELECTOR};

type Ids = HashMap<u32, u32>;

/// Links a body to its lamp brightness.
const LAMP_LINK: u32 = 0xda592d57;
/// A list of light joints with their brightness.
const LAMP_LEVELS: u32 = 0x17d70f63;
const LAMP_LEVEL: u32 = 0xf142c048;

/// The light types of a car with those that its own lamps need.
fn light_types(mut ids: Vec<u32>, needed: &[lights::LightType]) -> Vec<u32> {
    for t in needed {
        let first = ids.iter().position(|id| t.family.contains(id));
        match first {
            Some(_) if t.any => {}
            Some(i) => {
                ids.retain(|id| !t.family.contains(id));
                ids.insert(i, t.id);
            }
            None => ids.push(t.id),
        }
    }
    ids
}

#[test]
fn donors_get_the_light_types_of_the_lamps() {
    let t = |id, any| lights::LightType { id, family: &[1, 2, 3], any };
    assert_eq!(light_types(vec![9, 1, 3, 8], &[t(2, false)]), [9, 2, 8]);
    assert_eq!(light_types(vec![9, 1, 8], &[t(2, true)]), [9, 1, 8]);
    assert_eq!(light_types(vec![9, 8], &[t(2, true)]), [9, 8, 2]);
}

/// Gives the body `part` its own lamp levels and light types, because those of the donor suit the lamps of the donor.
/// Returns the new rows.
fn lamp_levels(d: &mut Doc, part: &mut [u8], name: &str, lamps: &lights::Lamps) -> Result<Vec<u64>> {
    let emergency = police::light_types(lamps);
    let lamps = lights::lighting(&lamps.glowing, lamps.halogen);
    let mut features = d.ids(part, 48);
    let found = d.rows(LAMP_LINK, 80).find(|(_, r)| features.contains(&u(r, 8))).map(|(i, r)| (i, r.to_vec()));
    let Some((link_block, mut link)) = found.filter(|_| !lamps.levels.is_empty() || !emergency.is_empty()) else {
        if !emergency.is_empty() { return Err(format!("{name}: missing emergency lamp link").into()); }
        return Ok(vec![]);
    };
    let donor = d.rows(LAMP_LEVELS, 32).find(|(_, r)| u(r, 8) == u(&link, 64)).map(|(i, r)| (i, r.to_vec()));
    let Some((level_block, mut levels)) = donor else {
        if !emergency.is_empty() { return Err(format!("{name}: missing lamp levels").into()); }
        return Ok(vec![]);
    };
    let mut list: Vec<(u32, f32)> =
        d.array(&levels, 16, 8).chunks_exact(8).map(|e| (u(e, 0), f32::from_bits(u(e, 4)))).collect();
    for (lamp, level) in lamps.levels.iter().map(|&(name, level)| (j(name), level)) {
        match list.iter_mut().find(|(k, _)| *k == lamp) {
            Some((_, old)) => *old = level,
            None => list.push((lamp, level)),
        }
    }
    let (link_id, level_id) = (j(&format!("{name}_lamp_link")), j(&format!("{name}_lamp_levels")));
    let used = |d: &Doc, id: u32| {
        d.rows(LAMP_LINK, 80).any(|(_, r)| u(r, 8) == id) || d.rows(LAMP_LEVELS, 32).any(|(_, r)| u(r, 8) == id)
    };
    if used(d, link_id) || used(d, level_id) {
        return Err(format!("{name}: lamp brightness key is taken").into());
    }
    let old = u(&link, 8);
    d.replace(&mut levels, 16, LAMP_LEVEL, 8, 4, &pack(list.into_iter().flat_map(|(k, v)| [k, v.to_bits()])));
    let types = d.ids(&link, 16);
    let mut own = light_types(types.clone(), &lamps.types);
    own.iter_mut().for_each(|id| *id = lamps.headlight(*id));
    own.retain(|id| !lamps.unwanted.contains(id));
    for &id in &emergency {
        if !own.contains(&id) { own.push(id); }
    }
    if own != types {
        d.replace(&mut link, 16, 0x4a, 4, 4, &pack(own));
    }
    let known = d.ids(&link, 48);
    let mut entries = lamps.blinking.map_or_else(|| known.clone(), |b| b.apply(known.clone()));
    if emergency.contains(&rageconv::convert::emergency::ROOF_TYPE) {
        for id in police::ROOF_PATTERNS {
            if !entries.contains(&id) { entries.push(id); }
        }
    }
    if entries != known {
        d.replace(&mut link, 48, 0x4a, 4, 4, &pack(entries));
    }
    put(&mut levels, 8, level_id);
    put(&mut link, 8, link_id);
    put(&mut link, 64, level_id);
    features.iter_mut().filter(|k| **k == old).for_each(|k| *k = link_id);
    d.replace(part, 48, 0x4a, 4, 4, &pack(features));
    Ok(vec![d.append(level_block, &levels, 16), d.append(link_block, &link, 16)])
}
fn remap(d: &mut Doc, row: &mut [u8], offsets: &[usize], map: &Ids) {
    for &o in offsets {
        let ids = d.ids(row, o);
        let new: Vec<_> = ids.iter().map(|x| *map.get(x).unwrap_or(x)).collect();
        if new != ids {
            d.replace(row, o, 0x4a, 4, 4, &pack(new))
        }
    }
}
fn choices(d: &mut Doc, child: &mut [u8], body: u32, new: u32, visual: &HashSet<u32>, variants: &Ids) {
    let mut groups = d.array(child, 48, 64).to_vec();
    let null = j("null");
    let mut changed = false;
    for group in groups.chunks_exact_mut(64) {
        // A choice can delegate to another configuration. Follow those links
        // even when none of the immediate part/weight pairs need filtering.
        // The inner arrays are shared with the stock car, so copy on write.
        let mut links = d.array(group, 40, 16).to_vec();
        for list in links.chunks_exact_mut(16) {
            remap(d, list, &[0], variants);
        }
        if links != d.array(group, 40, 16) {
            d.replace(group, 40, 0x5c, 16, 8, &links);
            changed = true;
        }
        let pairs: Vec<_> = d
            .array(group, 8, 8)
            .chunks_exact(8)
            .map(|w| (u(w, 0), u(w, 4)))
            .collect();
        let mut keep: Vec<_> = pairs
            .iter()
            .filter(|(id, _)| !visual.contains(id))
            .map(|&(id, w)| (if id == body { new } else { id }, w))
            .collect();
        if keep == pairs {
            continue;
        }
        changed = true;
        let gone = keep.len() != pairs.len();
        if gone && keep.iter().all(|p| p.0 == null) {
            keep = vec![(null, 100f32.to_bits())]
        }
        d.replace(
            group,
            8,
            0x6442e507,
            8,
            8,
            &pack(keep.iter().flat_map(|&(a, b)| [a, b])),
        );
        if !gone {
            continue;
        }
        let lookup: HashMap<_, _> = keep
            .iter()
            .enumerate()
            .map(|(i, p)| (p.0, i as u8))
            .collect();
        let default = *lookup.get(&null).unwrap_or(&0);
        let mut lists = d.array(group, 24, 16).to_vec();
        for item in lists.chunks_exact_mut(16) {
            let before = d.array(item, 0, 1);
            let indices: Vec<u8> = before
                .iter()
                .map(|&v| {
                    pairs
                        .get(v as usize)
                        .and_then(|(id, _)| lookup.get(if *id == body { &new } else { id }))
                        .copied()
                        .unwrap_or(default)
                })
                .collect();
            if before != indices {
                d.replace(item, 0, 0x11, 1, 1, &indices)
            }
        }
        if lists != d.array(group, 24, 16) {
            d.replace(group, 24, 0xb4e27fcc, 16, 16, &lists)
        }
    }
    if changed {
        d.replace(child, 48, 0x3aace08d, 64, 16, &groups)
    }
}
// Field 0xfb1f80ff ("handling") is distinct from the model hash and
// gameName. Keep explicit alternate setups and unset fields intact.
fn handling(row: &mut [u8], offset: usize, keys: Option<(u32, u32)>) {
    if let Some((old, new)) = keys {
        if old != 0 && u(row, offset) == old {
            put(row, offset, new);
        }
    }
}

pub fn clone(d: &mut Doc, template: &str, name: &str, private_handling: bool, lamps: &lights::Lamps) -> Result<()> {
    let keys = if private_handling {
        let old = u(d.model(template).ok_or("Missing donor model")?.1, 172);
        let new = u(d.model(name).ok_or("Missing imported model")?.1, 172);
        if new != j(name) {
            return Err("Private handling ID missing from model".into());
        }
        Some((old, new))
    } else {
        None
    };
    let (t, m) = (h(template), h(name));
    let profiles = 0x51019114;
    let parents: HashSet<_> = d.rows(profiles, 144).map(|(_, r)| u(r, 16)).collect();
    // A stock model can publish a bare group before its configured group.
    let configured: HashSet<_> = d.rows(0xfc1c7000, 240)
        .filter(|(_, r)| q(r, 24) == t).map(|(_, r)| u(r, 12)).collect();
    let (gb, group) = d
        .rows(0x78814510, 208)
        .filter(|(_, r)| {
            q(r, 24) == t
                && parents.contains(&u(r, 8))
                && (template != "dinghy" || u(r, 8) == 0x9188c58f)
        })
        .min_by_key(|(_, r)| !configured.contains(&u(r, 8)))
        .ok_or("Missing component group")?;
    let mut group = group.to_vec();
    let parent = u(&group, 8);
    let mut children: Vec<_> = d
        .rows(0xfc1c7000, 240)
        .filter(|(_, r)| u(r, 12) == parent)
        .map(|(i, r)| (i, r.to_vec()))
        .collect();
    let mut profiles: Vec<_> = d
        .rows(profiles, 144)
        .filter(|(_, r)| u(r, 16) == parent)
        .map(|(i, r)| (i, r.to_vec()))
        .collect();
    let (cb, component) = d
        .rows(0x77f2b89e, 48)
        .find(|(_, r)| q(r, 32) == t)
        .ok_or("Missing drawable")?;
    let body = u(component, 8);
    let mut component = component.to_vec();
    let (pb, part) = d
        .rows(0xcaef606, 72)
        .find(|(_, r)| d.ids(r, 32).contains(&body))
        .ok_or("Missing body part")?;
    let old = u(part, 8);
    let mut part = part.to_vec();
    // These optional prop sets have no drawable component of their own.
    // They place loose objects at donor coordinates, even when the model's
    // HAS_INTERIOR_EXTRAS flag is clear. Filter them like donor panels so
    // profiles and weighted choices cannot put them back on the import.
    let cabin = ["propset_interior", "propset_interior_seat", "propset_interior_door"].map(j);
    let car = d.model(template).is_some_and(|(_, row)| u(row, 560) == 0);
    let mut visual: HashSet<_> = d
        .rows(0xcaef606, 72)
        .filter(|(_, r)| u(r, 32) > 0 || (car && cabin.contains(&u(r, 12))))
        .map(|(_, r)| u(r, 8))
        .collect();
    let sets: HashMap<_, _> = d
        .rows(0xf5e9d7df, 32)
        .map(|(_, r)| (u(r, 8), d.ids(r, 16)))
        .collect();
    loop {
        let n = visual.len();
        for (_, r) in d.rows(0xcaef606, 72) {
            if d.ids(r, 48)
                .iter()
                .filter_map(|k| sets.get(k))
                .flatten()
                .any(|k| visual.contains(k))
            {
                visual.insert(u(r, 8));
            }
        }
        if n == visual.len() {
            break;
        }
    }
    visual.remove(&old);
    // The stock body also has indirect links to components. Drop optional
    // mount selectors for stripped drawables and clone links to the body
    // itself so the donor and other imports keep their own configuration.
    let features = d.ids(&part, 48);
    let catalog: HashSet<_> = d.ids(&group, 40).into_iter().collect();
    let removed: HashSet<_> = d.rows(0xcaef606, 72)
        .filter(|(_, r)| catalog.contains(&u(r, 8)))
        .flat_map(|(_, r)| d.ids(r, 32))
        .filter(|&id| id != body).collect();
    let mut omit: HashSet<_> = d.rows(MOUNT, 40)
        .filter(|(_, r)| features.contains(&u(r, 8))
            && mount_components(d, r).any(|id| removed.contains(&id)))
        .map(|(_, r)| u(r, 8)).collect();
    // A body selector can also reach removed stock drawables indirectly,
    // through an option set. Leave the original selector and parts untouched.
    let removed_parts: HashSet<_> = d.rows(0xcaef606, 72)
        .filter(|(_, r)| u(r, 8) != old && catalog.contains(&u(r, 8))
            && d.ids(r, 32).iter().any(|k| removed.contains(k)))
        .map(|(_, r)| u(r, 8)).collect();
    let removed_options: HashSet<_> = d.rows(OPTIONS, 72)
        .filter(|(_, r)| d.ids(r, 32).iter().any(|k| removed_parts.contains(k)))
        .map(|(_, r)| u(r, 8)).collect();
    omit.extend(d.rows(SELECTOR, 24)
        .filter(|(_, r)| features.contains(&u(r, 8))
            && (removed_parts.contains(&u(r, 20)) || removed_options.contains(&u(r, 20))))
        .map(|(_, r)| u(r, 8)));
    let body_links: Vec<_> = d.rows(BODY_LINK, 32)
        .filter(|(_, r)| features.contains(&u(r, 8)) && u(r, 24) == body)
        .map(|(block, r)| (block, r.to_vec())).collect();
    let mut map = Ids::new();
    d.id_snapshot.refresh(&d.blocks);
    for id in [body, old, parent]
        .into_iter()
        .chain(children.iter().chain(&profiles).map(|(_, r)| u(r, 8)))
        .chain(body_links.iter().map(|(_, r)| u(r, 8)))
    {
        let stem = format!("{name}_{id:08x}");
        let v = (0..256)
            .map(|i| {
                if i == 0 {
                    j(&stem)
                } else {
                    j(&format!("{stem}_{i}"))
                }
            })
            .find(|v| {
                *v != 0
                    && !map.values().any(|x| x == v)
                    && !d.id_snapshot.contains(*v)
            })
            .ok_or("No unused component ID")?;
        map.insert(id, v);
    }
    let new = map[&old];
    let filtered = |ids: Vec<u32>| {
        pack(
            ids.into_iter()
                .filter(|x| !visual.contains(x))
                .map(|x| if x == old { new } else { x }),
        )
    };
    put(&mut component, 8, map[&body]);
    set(&mut component, 32, m);
    let mut refs = vec![d.append(cb, &component, 16)];
    let mut feature_map = Ids::new();
    for (block, mut link) in body_links {
        let id = u(&link, 8);
        feature_map.insert(id, map[&id]);
        put(&mut link, 8, map[&id]);
        put(&mut link, 24, map[&body]);
        refs.push(d.append(block, &link, 8));
    }
    if !omit.is_empty() || !feature_map.is_empty() {
        let kept = features.into_iter().filter(|k| !omit.contains(k))
            .map(|k| feature_map.get(&k).copied().unwrap_or(k));
        d.replace(&mut part, 48, 0x4a, 4, 4, &pack(kept));
    }
    refs.extend(lamp_levels(d, &mut part, name, lamps)?);
    put(&mut part, 8, new);
    d.replace(&mut part, 32, 0x4a, 4, 4, &map[&body].to_le_bytes());
    refs.push(d.append(pb, &part, 8));
    put(&mut group, 8, map[&parent]);
    set(&mut group, 24, m);
    handling(&mut group, 32, keys);
    let cat = filtered(d.ids(&group, 40));
    d.replace(&mut group, 40, 0x4a, 4, 4, &cat);
    remap(d, &mut group, &[56, 72, 88, 144, 168], &map);
    let equipment = if lamps.police {
        Some(police::equip(d, &mut group)?)
    } else {
        None
    };
    let variants: Ids = children.iter().map(|(_, row)| {
        let id = u(row, 8);
        (id, map[&id])
    }).collect();
    for (_, r) in &mut children {
        let id = map[&u(r, 8)];
        put(r, 8, id);
        put(r, 12, map[&parent]);
        set(r, 24, m);
        handling(r, 16, keys);
        if let Some(&v) = map.get(&u(r, 124)) {
            put(r, 124, v)
        }
        choices(d, r, old, new, &visual, &variants);
        if let Some(choices) = &equipment {
            police::equip_body_variant(d, r, new, choices);
        }
        remap(d, r, &[32, 64, 160, 176], &map);
    }
    for (_, r) in &mut profiles {
        let id = map[&u(r, 8)];
        put(r, 8, id);
        put(r, 16, map[&parent]);
        handling(r, 20, keys);
        let items = filtered(d.ids(r, 32));
        d.replace(r, 32, 0x4a, 4, 4, &items);
        if lamps.police {
            police::equip_profile(d, r);
        }
        remap(d, r, &[48], &map)
    }
    for (i, r) in profiles.iter().chain(&children) {
        refs.push(d.append(*i, r, 16))
    }
    refs.push(d.append(gb, &group, 16));
    d.root(&refs);
    Ok(())
}

// Some special vehicles have only profiles. Require the single, unambiguous
// stock family and its complete profile count before accepting no variants.
pub(super) fn profile_only(d: &Doc, template: &str, count: usize) -> bool {
    let mut groups = d.rows(0x78814510, 208).filter(|(_, r)| q(r, 24) == h(template));
    let Some((_, row)) = groups.next() else { return false };
    let parent = u(row, 8);
    count > 0 && groups.next().is_none()
        && !d.rows(0xfc1c7000, 240).any(|(_, r)| u(r, 12) == parent || q(r, 24) == h(template))
        && d.rows(0x51019114, 144).filter(|(_, r)| u(r, 16) == parent).count() == count
}

/// Check links by following the final keys, independently of the clone's ID map.
pub fn verify_private(d: &Doc, template: &str, name: &str) -> Result<()> {
    let model = d.model(name).ok_or("Missing private model")?.1;
    if !d.ids(model, 64).contains(&j(&format!("{name}_handlinginfo"))) {
        return Err(format!("{name}: missing private AI dependency").into());
    }
    verify_links(d, template, name)
}

pub fn verify_links(d: &Doc, template: &str, name: &str) -> Result<()> {
    let model = d.model(name).ok_or("Missing private model")?.1;
    let old = u(d.model(template).ok_or("Missing donor")?.1, 172);
    let deps = d.ids(model, 64);
    if u(model, 172) != j(name)
        || !deps.contains(&j(&format!("{name}_vehicleinfostr")))
    {
        return Err(format!("{name}: broken private model dependencies").into());
    }
    let mut groups = d.rows(0x78814510, 208).filter(|(_, g)| q(g, 24) == h(name));
    let group = groups.next().ok_or("Missing private group")?.1;
    let parent = u(group, 8);
    let stale = |key| old != 0 && key == old;
    if groups.next().is_some() || stale(u(group, 32)) {
        return Err(format!("{name}: ambiguous group or inherited handling").into());
    }
    let catalog = d.ids(group, 40);
    let body = d
        .rows(0x77f2b89e, 48)
        .find(|(_, c)| q(c, 32) == h(name))
        .ok_or("Missing private component")?
        .1;
    if !d
        .rows(0x0caef606, 72)
        .any(|(_, part)| catalog.contains(&u(part, 8)) && d.ids(part, 32) == [u(body, 8)])
    {
        return Err(format!("{name}: catalog does not resolve to the private body").into());
    }
    let donor_variants: HashSet<_> = d.rows(0xfc1c7000, 240)
        .filter(|(_, r)| q(r, 24) == h(template))
        .map(|(_, r)| u(r, 8)).collect();
    for (ty, size, link, key) in [(0xfc1c7000, 240, 12, 16), (0x51019114, 144, 16, 20)] {
        let mut count = 0;
        for (_, row) in d.rows(ty, size).filter(|(_, r)| u(r, link) == parent) {
            if stale(u(row, key)) || (ty == 0xfc1c7000 && q(row, 24) != h(name)) {
                return Err(format!("{name}: stale family link in {:08x}", u(row, 8)).into());
            }
            if ty == 0xfc1c7000 {
                for choice in d.array(row, 48, 64).chunks_exact(64) {
                    for list in d.array(choice, 40, 16).chunks_exact(16) {
                        if d.ids(list, 0).iter().any(|k| donor_variants.contains(k)) {
                            return Err(format!("{name}: nested choice still selects a {template} configuration").into());
                        }
                    }
                }
            }
            count += 1;
        }
        if count == 0 && !(ty == 0xfc1c7000 && profile_only(d, template,
            d.rows(0x51019114, 144).filter(|(_, r)| u(r, 16) == parent).count())) {
            return Err(format!("{name}: missing family records {ty:08x}").into());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires WORKSHOP_REFERENCE_DIR"]
fn cabin_props_are_filtered_from_imports_only() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let mut d = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let cabin: HashSet<_> = d.rows(0xcaef606, 72)
        .filter(|(_, p)| matches!(u(p, 12), 0xac89920d | 0x4acff0eb | 0xfc3062ec))
        .map(|(_, p)| u(p, 8)).collect();
    let slots = |doc: &Doc, model: &str| {
        let (_, group) = doc.rows(0x78814510, 208).find(|(_, g)| q(g, 24) == h(model)).unwrap();
        let parent = u(group, 8);
        let mut refs = [doc.ids(group, 40), Vec::new(), Vec::new()];
        for (_, profile) in doc.rows(0x51019114, 144).filter(|(_, p)| u(p, 16) == parent) {
            refs[1].extend(doc.ids(profile, 32));
        }
        for (_, variant) in doc.rows(0xfc1c7000, 240).filter(|(_, v)| u(v, 12) == parent) {
            for choice in doc.array(variant, 48, 64).chunks_exact(64) {
                refs[2].extend(doc.array(choice, 8, 8).chunks_exact(8).map(|p| u(p, 0)));
            }
        }
        refs
    };
    let stock = slots(&d, "dominator");
    assert!(stock.iter().all(|list| list.iter().any(|k| cabin.contains(k))));
    d.insert("dominator", "clean_gta5", false)?;
    clone(&mut d, "dominator", "clean_gta5", false, &Default::default())?;
    d.flush();
    let out = Doc::new(d.data, 68, 0)?;
    assert_eq!(slots(&out, "dominator"), stock);
    let clean = slots(&out, "clean_gta5");
    assert!(clean.iter().flatten().all(|k| !cabin.contains(k)));
    // Retain ordinary cargo support. The spawn script handles loose junk.
    assert!(out.rows(0xcaef606, 72).any(|(_, p)|
        u(p, 12) == j("cargo") && clean[0].contains(&u(p, 8))));
    Ok(())
}

#[test]
fn nested_choices_copy_only_local_variant_links_without_changing_the_donor() {
    let mut header = vec![0; 80];
    set(&mut header, 40, 0x50000000);
    set(&mut header, 56, 0x50000000);
    let mut d = Doc::new(header, 0, 80).unwrap();
    d.blocks.push((0x4a, pack([12, 81, 12])));
    d.blocks.push((0x5c, pack([3, 3, 1, 0])));
    let mut group = vec![0; 64];
    group[40..56].copy_from_slice(&pack([1, 1, 2, 0]));
    d.blocks.push((0x3aace08d, group));
    let mut stock = vec![0; 240];
    stock[48..64].copy_from_slice(&pack([1, 1, 3, 0]));
    let mut private = stock.clone();
    choices(&mut d, &mut private, 17, 19, &HashSet::new(), &Ids::from([(12, 27)]));
    let ids = |r: &[u8]| d.ids(d.array(d.array(r, 48, 64), 40, 16), 0);
    assert_eq!(ids(&stock), [12, 81, 12]);
    assert_eq!(ids(&private), [27, 81, 27]);
}

#[test]
fn handling_only_replaces_inherited_nonzero_keys() {
    for (key, keys, expected) in [
        (0, Some((0, 2)), 0),
        (1, Some((1, 2)), 2),
        (3, Some((1, 2)), 3),
        (1, None, 1),
    ] {
        let mut row = pack([42, key, 7]);
        handling(&mut row, 4, keys);
        assert_eq!(words(&row), [42, expected, 7]);
    }
}
