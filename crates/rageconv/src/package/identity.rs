//! Inspect the *published* private identity records. Unreferenced bytes in
//! PRD0 blocks are not themselves evidence that a record is published.
use super::*;
const IDENTITY: u32 = 0xf14244fd;
const PAIR: u32 = 0xf9749148;

fn inspect(doc: &Doc, layout: &Layout, name: &str) -> Result<Vec<(usize, u64)>> {
    let root = &doc.blocks[layout.root].1;
    let mut primary = 0;
    let mut others = vec![];
    for (index, entry) in doc.array(root, 40, 8).chunks_exact(8).enumerate() {
        let (block, offset) = loc(q(entry, 0));
        let (ty, bytes) = doc.blocks.get(block).ok_or("Invalid identity reference")?;
        if *ty != IDENTITY {
            continue;
        }
        let row = bytes
            .get(offset..offset + 192)
            .ok_or("Short identity record")?;
        let owner = q(row, 8);
        if owner == h(name) {
            primary += 1
        } else {
            others.push((index, owner))
        }
    }
    if primary != 1 {
        return Err(format!("{name}: expected one primary identity, found {primary}").into());
    }
    Ok(others)
}

pub fn finish(doc: &mut Doc, layout: &Layout, vi: &Path, donor: &str, name: &str) -> Result<()> {
    // Some motorcycle files also publish a linked stock variant. The
    // import only owns its primary record, even across repeated conversions.
    if layout.group == "motorbikes" && !inspect(doc, layout, name)?.is_empty() {
        let master = Doc::stock(fs::read(vi.join(MASTER))?)?;
        isolate(doc, layout, &master, donor, name)?;
    }
    for (_, owner) in inspect(doc, layout, name)? {
        println!("workshop:{name} also publishes stock identity {owner:016x}");
    }
    Ok(())
}

// Keep the allocated block and all offsets unchanged.
// Remove a single root reference only when the stock document ties the
// secondary key to the donor and has no matching link for the import.
fn isolate(doc: &mut Doc, layout: &Layout, master: &Doc, donor: &str, name: &str) -> Result<()> {
    let other = inspect(doc, layout, name)?;
    let &[(index, owner)] = other.as_slice() else {
        return Err("Expected one secondary identity".into());
    };
    let links: Vec<_> = master
        .rows(PAIR, 48)
        .filter(|(_, r)| q(r, 24) == owner)
        .map(|(_, r)| q(r, 16))
        .collect();
    if links != [h(donor)] || h(name) == h(donor) {
        return Err("Unverified donor identity link".into());
    }
    let root = &mut doc.blocks[layout.root].1;
    let n = u(root, 40);
    let (block, offset) = loc(q(root, 48));
    if offset != 0 || n != u(root, 44) {
        return Err("Unexpected root layout".into());
    }
    put(root, 40, n - 1);
    // Retain the original capacity. Only the count and active vector change.
    let vector = &mut doc.blocks[block].1;
    if vector.len() != n as usize * 8 {
        return Err("Unexpected vector length".into());
    }
    vector.copy_within(8 * (index + 1).., 8 * index);
    vector[8 * (n as usize - 1)..].fill(0);
    // The two edits have fixed size. A full flush would also round private
    // resources to a 64 KiB page and rewrite the page count.
    doc.write_fixed_blocks(&[layout.root, block])?;
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    use std::io::Write;
    let [vi, donor, name, output] = args else {
        return Err("Expected reference directory, donor, model name and new output file".into());
    };
    let vi = Path::new(vi);
    let layouts = layouts();
    let layout = layouts.get(donor).ok_or("Unknown donor")?;
    let data = vehicle::identity(vi, layout, donor, name)?;
    let mut doc = Doc::new(data, layout.root, layout.used)?;
    let stock = Doc::stock(fs::read(vi.join(MASTER))?)?;
    isolate(&mut doc, layout, &stock, donor, name)?;
    let reopened = Doc::new(doc.data, layout.root, layout.used)?;
    if !inspect(&reopened, layout, name)?.is_empty() {
        return Err("Secondary identity still published".into());
    }
    fs::File::create_new(output)?.write_all(&loose(3, reopened.data, &[]))?;
    Ok(())
}

#[test]
#[ignore = "requires WORKSHOP_REFERENCE_DIR"]
fn stock_secondary_links() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let stock = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let name = "identity_fixture_gta5";
    let mut found = 0;
    for (donor, layout) in layouts() {
        let data = vehicle::identity(&vi, &layout, &donor, name)?;
        let mut doc = Doc::new(data, layout.root, layout.used)?;
        let vector = |d: &Doc| d.array(&d.blocks[layout.root].1, 40, 8).to_vec();
        let mut expected = vector(&doc);
        let other = inspect(&doc, &layout, name)?;
        if other.is_empty() {
            assert!(isolate(&mut doc, &layout, &stock, &donor, name).is_err());
            continue;
        }
        found += 1;
        let index = other[0].0;
        expected.drain(index * 8..index * 8 + 8);
        isolate(&mut doc, &layout, &stock, &donor, name)?;
        let reopened = Doc::new(doc.data, layout.root, layout.used)?;
        assert_eq!(vector(&reopened), expected);
        assert!(inspect(&reopened, &layout, name)?.is_empty());
    }
    assert_eq!(found, 9);
    Ok(())
}
