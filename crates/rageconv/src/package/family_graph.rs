//! Validate the reachable, published configuration after the master is serialized.
//! Record IDs are scoped by type. A number in a slot, handling, or label field
//! can also be a valid part ID, so raw byte searches are not sufficient.
use super::*;
use std::collections::VecDeque;

const FAMILY: u32 = 0x78814510;
const VARIANT: u32 = 0xfc1c7000;
const PROFILE: u32 = 0x51019114;
const PART: u32 = 0x0caef606;
const SET: u32 = 0xf5e9d7df;
const COMPONENT: u32 = 0x77f2b89e;
pub(super) const MOUNT: u32 = 0x6191ddc2;
pub(super) const BODY_LINK: u32 = 0xabfa1e31;
pub(super) const SELECTOR: u32 = 0x51aab7c1;
pub(super) const OPTIONS: u32 = 0x63368d27;
const FEATURES: [u32; 4] = [SET, MOUNT, BODY_LINK, SELECTOR];

pub(super) fn mount_components<'a>(d: &'a Doc, r: &'a [u8]) -> impl Iterator<Item = u32> + 'a {
    std::iter::once(u(r, 20)).chain(d.array(r, 24, 12).chunks_exact(12).map(|x| u(x, 8)))
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
struct Key(u32, u32);

pub(super) struct Graph<'a> {
    d: &'a Doc,
    rows: HashMap<Key, &'a [u8]>,
    children: HashMap<u32, Vec<Key>>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(d: &'a Doc) -> Result<Self> {
        let mut rows = HashMap::new();
        let mut children: HashMap<u32, Vec<Key>> = HashMap::new();
        // Only root references are published. Allocated stock bytes left
        // behind after copy-on-write are not entry points.
        for entry in d.array(&d.blocks[68].1, 40, 8).chunks_exact(8) {
            let (block, at) = loc(q(entry, 0));
            let (ty, bytes) = d.blocks.get(block).ok_or("Invalid master root reference")?;
            let size = match *ty {
                FAMILY => 208,
                VARIANT => 240,
                PROFILE => 144,
                PART | OPTIONS => 72,
                SET | BODY_LINK => 32,
                COMPONENT => 48,
                MOUNT => 40,
                SELECTOR => 24,
                _ => continue,
            };
            let row = bytes
                .get(at..at + size)
                .ok_or("Short published configuration record")?;
            let key = Key(*ty, u(row, 8));
            if rows.insert(key, row).is_some() {
                return Err(format!("Duplicate configuration {:08x}/{:08x}", ty, key.1).into());
            }
            match *ty {
                VARIANT => children.entry(u(row, 12)).or_default().push(key),
                PROFILE => children.entry(u(row, 16)).or_default().push(key),
                _ => (),
            }
        }
        Ok(Self { d, rows, children })
    }

    pub(super) fn check(&self, name: &str, template: &str) -> Result<Value> {
        let model = h(name);
        let mut roots = self
            .rows
            .iter()
            .filter(|(k, r)| k.0 == FAMILY && q(r, 24) == model);
        let (&root, _) = roots
            .next()
            .ok_or_else(|| format!("{name}: missing published configuration"))?;
        if roots.next().is_some() {
            return Err(format!("{name}: ambiguous family").into());
        }
        self.walk(root, model, name, template)
    }

    fn walk(&self, root: Key, model: u64, name: &str, template: &str) -> Result<Value> {
        let mut queue = VecDeque::from([root]);
        // The predecessor table both bounds cycles and gives the shortest failing path.
        let mut via: HashMap<Key, Option<Key>> = HashMap::from([(root, None)]);
        let mut counts = BTreeMap::new();
        let mut body = false;
        let mut external = HashSet::new();
        let mut leaks = Vec::new();
        let d = self.d;
        while let Some(key) = queue.pop_front() {
            let r = self.rows[&key];
            let mut edges = Vec::new();
            let mut ids =
                |ty, values: Vec<u32>| edges.extend(values.into_iter().map(|id| Key(ty, id)));
            let mut foreign = false;
            let label = match key.0 {
                FAMILY => {
                    ids(PART, d.ids(r, 40));
                    edges.extend(self.children.get(&key.1).into_iter().flatten().copied());
                    "families"
                }
                VARIANT => {
                    foreign = u(r, 12) != root.1 || q(r, 24) != model;
                    ids(VARIANT, vec![u(r, 124)]);
                    for offset in [32, 64] {
                        ids(VARIANT, d.ids(r, offset));
                    }
                    for choice in d.array(r, 48, 64).chunks_exact(64) {
                        ids(
                            PART,
                            d.array(choice, 8, 8)
                                .chunks_exact(8)
                                .map(|p| u(p, 0))
                                .collect(),
                        );
                        for list in d.array(choice, 40, 16).chunks_exact(16) {
                            ids(VARIANT, d.ids(list, 0));
                        }
                    }
                    "configurations"
                }
                PROFILE => {
                    ids(PART, d.ids(r, 32));
                    "profiles"
                }
                PART => {
                    for id in d.ids(r, 32) {
                        let target = Key(COMPONENT, id);
                        let Some(c) = self.rows.get(&target) else {
                            return Err(format!(
                                "{name}: missing component {id:08x} in part {:08x}",
                                key.1
                            )
                            .into());
                        };
                        // Wheel resources can be private or deliberately use the
                        // shared wheel catalog. A stock body is never a wheel.
                        if wheels::SLOTS.contains(&u(r, 12))
                            && u(c, 12) == 0
                            && q(c, 32) != h(template)
                        {
                            *counts.entry("wheel_links").or_insert(0usize) += 1;
                        } else {
                            edges.push(target);
                        }
                    }
                    for id in d.ids(r, 48) {
                        for ty in FEATURES {
                            if self.rows.contains_key(&Key(ty, id)) {
                                edges.push(Key(ty, id));
                            }
                        }
                    }
                    "parts"
                }
                SET => {
                    ids(PART, d.ids(r, 16));
                    "part_sets"
                }
                SELECTOR => {
                    let id = u(r, 20);
                    if self.rows.contains_key(&Key(OPTIONS, id)) {
                        edges.push(Key(OPTIONS, id));
                    } else {
                        edges.push(Key(PART, id));
                    }
                    "selectors"
                }
                OPTIONS => {
                    ids(PART, d.ids(r, 32));
                    "option_sets"
                }
                MOUNT => {
                    ids(COMPONENT, mount_components(d, r).collect());
                    "mounts"
                }
                BODY_LINK => {
                    edges.push(Key(COMPONENT, u(r, 24)));
                    "body_links"
                }
                COMPONENT => {
                    foreign = q(r, 32) != model;
                    body |= !foreign;
                    "components"
                }
                _ => unreachable!(),
            };
            if foreign {
                let mut path = vec![];
                let mut cursor = Some(key);
                while let Some(k) = cursor {
                    path.push(format!("{:08x}/{:08x}", k.0, k.1));
                    cursor = via[&k];
                }
                path.reverse();
                leaks.push(format!("foreign {label} via {}", path.join(" -> ")));
            }
            *counts.entry(label).or_insert(0usize) += 1;
            for next in edges {
                if next.1 == 0 || next.1 == j("null") {
                    continue;
                }
                if !self.rows.contains_key(&next) {
                    // Optional IDs may refer to external catalogs. Keep them visible
                    // in the audit without guessing that they belong to this family.
                    external.insert(next);
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(e) = via.entry(next) {
                    e.insert(Some(key));
                    queue.push_back(next);
                }
            }
        }
        if !leaks.is_empty() {
            return Err(format!("{name} (donor {template}): {}", leaks.join("; ")).into());
        }
        let profiles = counts.get("profiles").copied().unwrap_or(0);
        if !body || profiles == 0 || (!counts.contains_key("configurations")
            && !family::profile_only(self.d, template, profiles)) {
            return Err(format!("{name}: incomplete published configuration").into());
        }
        counts.insert("unresolved_ids", external.len());
        Ok(json!(counts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        let mut header = vec![0; 80];
        set(&mut header, 40, 0x50000000);
        set(&mut header, 56, 0x50000000);
        let mut d = Doc::new(header, 68, 80).unwrap();
        d.blocks.resize(69, (0, vec![]));
        d.blocks[68].1 = vec![0; 64];
        d.blocks.push((0x13, Vec::new()));
        set(&mut d.blocks[68].1, 48, 69);
        d
    }
    fn publish(d: &mut Doc, ty: u32, id: u32, mut r: Vec<u8>) -> usize {
        put(&mut r, 8, id);
        let b = d.blocks.len();
        d.blocks.push((ty, r));
        d.root(&[b as u64]);
        b
    }
    fn list(d: &mut Doc, r: &mut [u8], offset: usize, n: u32, bytes: Vec<u8>) {
        put(r, offset, n);
        set(r, offset + 8, d.blocks.len() as u64);
        d.blocks.push((0x4a, bytes));
    }

    #[test]
    fn visits_cycles_once_and_catches_indirect_visual_links() {
        let mut d = doc();
        let mut group = vec![0; 208];
        set(&mut group, 24, h("import"));
        list(&mut d, &mut group, 40, 1, pack([50]));
        publish(&mut d, FAMILY, 1, group);
        let mut profile = vec![0; 144];
        put(&mut profile, 16, 1);
        publish(&mut d, PROFILE, 2, profile);
        let mut part = vec![0; 72];
        list(&mut d, &mut part, 32, 1, pack([21]));
        list(&mut d, &mut part, 48, 1, pack([31]));
        publish(&mut d, PART, 50, part);
        let mut component = vec![0; 48];
        set(&mut component, 32, h("import"));
        publish(&mut d, COMPONENT, 21, component.clone());
        set(&mut component, 32, h("donor"));
        publish(&mut d, COMPONENT, 22, component);
        let mut set_record = vec![0; 32];
        list(&mut d, &mut set_record, 16, 2, pack([50, 51]));
        publish(&mut d, SET, 31, set_record);
        let mut child = vec![0; 72];
        list(&mut d, &mut child, 48, 1, pack([81]));
        publish(&mut d, PART, 51, child);
        let mut mount = vec![0; 40];
        put(&mut mount, 20, 21);
        let at = publish(&mut d, MOUNT, 81, mount);
        let mut config = vec![0; 240];
        put(&mut config, 12, 1);
        set(&mut config, 24, h("import"));
        put(&mut config, 124, 50);
        let owner = publish(&mut d, VARIANT, 50, config.clone());
        put(&mut config, 12, 99);
        set(&mut config, 24, h("donor"));
        publish(&mut d, VARIANT, 52, config);
        let check = |d: &Doc| Graph::new(d).unwrap().check("import", "donor");
        let ok = check(&d).unwrap();
        assert_eq!(ok["parts"], 2);
        assert_eq!(ok["configurations"], 1);
        put(&mut d.blocks[at].1, 20, 22);
        let err = check(&d).unwrap_err().to_string();
        assert!(
            err.contains("6191ddc2") && err.contains("77f2b89e/00000016"),
            "{err}"
        );
        put(&mut d.blocks[at].1, 20, 21);
        put(&mut d.blocks[owner].1, 124, 52);
        assert!(check(&d)
            .unwrap_err()
            .to_string()
            .contains("fc1c7000/00000034"));
    }

    #[test]
    fn only_wheel_slots_accept_a_wheel_model() {
        let check = |slot: u32| {
            let mut d = doc();
            let mut group = vec![0; 208];
            set(&mut group, 24, h("import"));
            list(&mut d, &mut group, 40, 2, pack([50, 51]));
            publish(&mut d, FAMILY, 1, group);
            let mut profile = vec![0; 144];
            put(&mut profile, 16, 1);
            publish(&mut d, PROFILE, 2, profile);
            for (part_id, slot, component_id, model) in
                [(50, 0, 21, "import"), (51, slot, 22, "rim_import")]
            {
                let mut part = vec![0; 72];
                put(&mut part, 12, slot);
                list(&mut d, &mut part, 32, 1, pack([component_id]));
                publish(&mut d, PART, part_id, part);
                let mut component = vec![0; 48];
                set(&mut component, 32, h(model));
                publish(&mut d, COMPONENT, component_id, component);
            }
            let mut config = vec![0; 240];
            put(&mut config, 12, 1);
            set(&mut config, 24, h("import"));
            publish(&mut d, VARIANT, 52, config);
            Graph::new(&d).unwrap().check("import", "donor")
        };
        for slot in wheels::SLOTS {
            assert_eq!(check(slot).unwrap()["wheel_links"], 1);
        }
        let err = check(j("bonnet")).unwrap_err().to_string();
        assert!(err.contains("foreign components"), "{err}");
    }

    #[test]
    #[ignore = "read-only audit of WORKSHOP_TEST_REGISTRATION"]
    fn published_fleet() -> Result<()> {
        let dir = PathBuf::from(std::env::var_os("WORKSHOP_TEST_REGISTRATION").unwrap());
        let reports = read_json(&dir.join(REPORT))?;
        let raw = fs::read(dir.join(MASTER))?;
        assert_eq!(reports["sha256"], digest(&raw));
        let doc = Doc::new(raw[16..].to_vec(), 68, 0)?;
        let graph = Graph::new(&doc)?;
        let mut failed = 0;
        for (name, template) in reports["templates"].as_object().unwrap() {
            match graph.check(name, template.as_str().unwrap()) {
                Ok(report) => eprintln!("{name} {report}"),
                Err(e) => {
                    failed += 1;
                    eprintln!("{e}");
                }
            }
        }
        assert_eq!(failed, 0);
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn all_registered_donors_roundtrip() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut d = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let donors = layouts();
        let levels = |d: &Doc| -> HashMap<u32, Vec<u8>> {
            d.rows(0x17d70f63, 32).map(|(_, r)| (u(r, 8), d.array(r, 16, 8).to_vec())).collect()
        };
        let stock = levels(&d);
        let lamps = lights::Lamps {
            glowing: ["brakelight_l", "indicator_lm"].map(String::from).into(),
            ..Default::default()
        };
        for (template, layout) in &donors {
            let name = format!("test_{template}_gta5");
            register(&mut d, &vi, &name, template, layout, false, false, &lamps)?;
        }
        d.flush();
        let after = levels(&d);
        assert!(stock.iter().all(|(k, v)| after.get(k) == Some(v)), "the donors keep their lamp brightness");
        let own = &after[&j("test_asterope2_gta5_lamp_levels")];
        let level = |lamp: &str| f32::from_bits(u(own.chunks_exact(8).find(|e| u(e, 0) == j(lamp)).unwrap(), 4));
        assert_eq!(level("brakelight_l"), 1.);
        // The donor has bulbs and no signals on the lid.
        let types = |name: &str| d.rows(0xda592d57, 80).find(|(_, r)| u(r, 8) == j(name)).map(|(_, r)| d.ids(r, 16)).unwrap();
        assert!([0x75a1f609, 0x57b2dfc6].iter().all(|id| types("test_asterope2_gta5_lamp_link").contains(id)));
        assert!(!types("test_asterope2_gta5_lamp_link").contains(&0x0db39fa1));
        let reopened = Doc::new(d.data, 68, 0)?;
        let graph = Graph::new(&reopened)?;
        for template in donors.keys() {
            let report = graph.check(&format!("test_{template}_gta5"), template)?;
            eprintln!("{template} {report}");
        }
        Ok(())
    }
}
