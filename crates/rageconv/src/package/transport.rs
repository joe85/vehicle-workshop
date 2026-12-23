//! Extend the stock vehicle layout PSIN for mirrored entries. VISE matches
//! streamed type 11 files by stem. The native key contains a slash, so use
//! a flat filename with the same JOAAT model-data identifier (0xe8d7ee77).
use super::*;
use flate2::bufread::ZlibDecoder;
use std::io::Read;
pub const FILE: &str = "vw_layout_tj80oia.zmt";
pub const ENTRY_FILE: &str = "vw_entry_w3imx9a.zmt";
pub const STREAMS: [(&str, &str); 2] = [
    (FILE, "layout_stream_sha256"),
    (ENTRY_FILE, "entry_stream_sha256"),
];
const ENTRY_NAMES: [&str; 2] = [
    "workshop_aircraft_pilot_right",
    "workshop_aircraft_passenger_left",
];
const STOCK_ENTRIES: [u32; 2] = [0xed737951, 0xed5f417f];
pub const LEGACY_PATH: &str = "platform/packs/base/data/transport/transport_metadata.rpf";
const SHA: &str = "1c712fd1c445cf74dbd422274312d872f0d35498af9ae2212e82fa1cbec6ac0e";
const PAIRS: [(&str, u32, &str); 2] = [
    ("maverick", 0x5a8044d7, "layout_workshop_heli_tandem_rl"),
    ("mammatus", 0x5c11f430, "layout_workshop_plane_tandem_rl"),
];

// The compact coupe layout has a normal door pair and two alternative
// front pairs. Leave the seven intervening points in their original slots.
const CAR_LAYOUT: u32 = 0x93bf491d;
const RHD: &str = "layout_workshop_coupe_rhd";
type EntryPair = (usize, [u32; 2], [&'static str; 2]);
const CANOPY: [EntryPair; 1] = [(0, STOCK_ENTRIES, ENTRY_NAMES)];
const FRONT: [EntryPair; 3] = [
    (
        0,
        [0x0f179e39, 0xacd9425f],
        [
            "workshop_coupe_driver_right",
            "workshop_coupe_passenger_left",
        ],
    ),
    (
        2,
        [0x7b7e2fdd, 0x6de9c14f],
        ["workshop_coupe_handle_right", "workshop_coupe_handle_left"],
    ),
    (
        11,
        [0x8920826b, 0x620b1da0],
        ["workshop_coupe_open_right", "workshop_coupe_open_left"],
    ),
];

pub fn supported(t: &str) -> bool {
    PAIRS.iter().any(|p| p.0 == t)
}

pub fn register_layout(d: &mut Doc, n: &str, t: &str) -> Result<u32> {
    let (_, stock, key) = PAIRS
        .iter()
        .find(|p| p.0 == t)
        .ok_or("Unsupported aircraft layout")?;
    assign_layout(d, n, *stock, key)
}

// The skeleton donor pool is much smaller than the native layout catalog.
// Only bind names used by a stock model of the same vehicle type.
pub fn register_source(
    d: &mut Doc,
    n: &str,
    native: &HashSet<(u32, u32)>,
    layout: &str,
) -> Result<Option<u32>> {
    let (_, row) = d.model(n).ok_or("Vehicle registration missing")?;
    let key = j(layout);
    if layout.is_empty() || !native.contains(&(u(row, 560), key)) {
        return Ok(None);
    }
    let stock = u(row, 256);
    if stock != key {
        assign_layout(d, n, stock, layout)?;
    }
    Ok(Some(key))
}

pub fn register_rhd(d: &mut Doc, n: &str) -> Result<Option<u32>> {
    let (_, row) = d.model(n).ok_or("Car registration missing")?;
    if u(row, 256) != CAR_LAYOUT {
        return Ok(None);
    }
    assign_layout(d, n, CAR_LAYOUT, RHD).map(Some)
}

fn assign_layout(d: &mut Doc, n: &str, stock: u32, key: &str) -> Result<u32> {
    let (i, row) = d.model(n).ok_or("Vehicle registration missing")?;
    let id = q(row, 8);
    let row = d.blocks[i]
        .1
        .chunks_exact_mut(1152)
        .find(|r| q(r, 8) == id)
        .ok_or("Vehicle model missing")?;
    if u(row, 256) != stock {
        return Err("Unexpected vehicle donor layout".into());
    }
    put(row, 256, j(key));
    Ok(j(key))
}

fn extend(
    raw: &[u8],
    blocks: usize,
    edit: impl FnOnce(&mut [Vec<u8>]) -> Result<()>,
) -> Result<Vec<u8>> {
    let header = 16 * (blocks + 1);
    let mut at = header;
    let mut b = vec![vec![]];
    for i in 0..blocks {
        let len = u(raw, 12 + 16 * i) as usize;
        b.push(raw[at..at + len].to_vec());
        at = (at + len).next_multiple_of(16);
    }
    edit(&mut b)?;
    let mut out = raw[..header].to_vec();
    for (i, data) in b.iter().skip(1).enumerate() {
        put(&mut out, 12 + 16 * i, data.len() as u32);
        out.extend(data);
        out.resize(out.len().next_multiple_of(16), b'p');
    }
    let end = out.len() as u32;
    out[4..8].copy_from_slice(&end.to_be_bytes());
    out.extend(&raw[at..]);
    handling::finish_psin(&mut out);
    Ok(out)
}

fn add_layout(
    b: &mut [Vec<u8>],
    donor: u32,
    name: &str,
    pairs: &[EntryPair],
    seat_count: usize,
    point_count: usize,
) -> Result<()> {
    let mut row = b[2]
        .chunks_exact(160)
        .find(|r| u(r, 8) == donor)
        .ok_or("Missing native vehicle layout")?
        .to_vec();
    if b[2].chunks_exact(160).any(|r| u(r, 8) == j(name)) {
        return Err("Duplicate vehicle layout".into());
    }
    let (block, base) = loc(q(&row, 32));
    let (seat_block, seats_at) = loc(q(&row, 16));
    if block != 1
        || seat_block != 7
        || u16at(&row, 24) < seat_count
        || u16at(&row, 40) < point_count
    {
        return Err("Incompatible vehicle layout".into());
    }
    let mut points = b[1][base..base + 24 * point_count].to_vec();
    let mut seats = b[7][seats_at..seats_at + 32 * seat_count].to_vec();
    // Only the two reassigned seats lose shuffle links. Aircraft also
    // truncate their donor's extra rows to match the tandem cabin.
    for seat in seats.chunks_exact_mut(32).take(2) {
        seat[8..24].fill(0);
    }
    for &(first, stock, names) in pairs {
        for side in 0..2 {
            let seat = 1 - side;
            let start = (first + side) * 24;
            let point = &mut points[start..start + 24];
            let (access_block, at) = loc(q(point, 8));
            if u(point, 0) != stock[side]
                || u16at(point, 16) != 1
                || access_block != 3
                || u(&b[3], at + 4) != u(&seats, side * 32)
            {
                return Err("Unexpected front seat access".into());
            }
            // Animation and access archetype follow the physical side.
            // The seat, door and handle follow the occupant's role.
            let archetype = u(&b[3], at);
            set(point, 8, ((b[3].len() as u64) << 20) | 3);
            put(point, 0, j(names[seat]));
            b[3].extend_from_slice(&archetype.to_le_bytes());
            b[3].extend_from_slice(&seats[seat * 32..seat * 32 + 4]);
        }
    }
    put(&mut row, 8, j(name));
    set(&mut row, 16, ((b[7].len() as u64) << 20) | 7);
    put(&mut row, 24, seat_count as u32 * 0x10001);
    set(&mut row, 32, ((b[1].len() as u64) << 20) | 1);
    put(&mut row, 40, point_count as u32 * 0x10001);
    b[7].extend(seats);
    b[1].extend(points);
    let ptr = ((b[2].len() as u64) << 20) | 2;
    b[8].extend_from_slice(&ptr.to_le_bytes());
    b[2].extend_from_slice(&row);
    let count = (b[8].len() / 8) as u32;
    put(&mut b[9], 40, count);
    put(&mut b[9], 44, count);
    Ok(())
}

// SeatInfo names the door independently of EntryPointInfo. Preserve each
// seat's door, window and handle. Take only the approach side and extra
// points from the opposite entry, just as in the source tandem layout.
fn add_entries(b: &mut [Vec<u8>], (_, ids, names): EntryPair) -> Result<()> {
    let stock: Vec<_> = ids
        .iter()
        .map(|id| {
            b[1].chunks_exact(88)
                .find(|p| u(p, 8) == *id)
                .map(|p| p.to_vec())
                .ok_or("Missing native vehicle entry")
        })
        .collect::<std::result::Result<_, _>>()?;
    for seat in 0..2 {
        let key = j(names[seat]);
        let mut row = stock[seat].clone();
        if u(&row, 36) != 1 + seat as u32 || b[1].chunks_exact(88).any(|e| u(e, 8) == key) {
            return Err("Unexpected vehicle entry point".into());
        }
        put(&mut row, 8, key);
        for field in [36, 44] {
            put(&mut row, field, u(&stock[1 - seat], field));
        }
        let ptr = ((b[1].len() as u64) << 20) | 1;
        b[2].extend_from_slice(&ptr.to_le_bytes());
        b[1].extend_from_slice(&row);
    }
    let count = (b[2].len() / 8) as u32;
    put(&mut b[4], 40, count);
    put(&mut b[4], 44, count);
    Ok(())
}

fn stock(vi: &Path) -> Result<Vec<u8>> {
    let archive = fs::read(vi.join("transport_metadata.rpf"))?;
    if digest(&archive) != SHA {
        return Err("Unsupported transport archive".into());
    }
    Ok(archive)
}

fn stock_layouts(archive: &[u8]) -> Result<Vec<u8>> {
    // The third page is stored raw.
    let pages = [
        (0x4b000, 18620),
        (0x4f8c0, 41669),
        (0x59b90, 65536),
        (0x69b90, 10777),
    ];
    let mut raw = Vec::new();
    for (start, len) in pages {
        let bytes = &archive[start..start + len];
        if len == 65536 {
            raw.extend(bytes);
        } else {
            ZlibDecoder::new(bytes).read_to_end(&mut raw)?;
        }
    }
    if raw.len() != 207392 || !raw.starts_with(b"PSIN") {
        return Err("Invalid stock vehicle layout PSIN".into());
    }
    Ok(raw)
}

fn stock_entries(archive: &[u8]) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    for (start, len) in [(0x39000, 8488), (0x3b130, 38392)] {
        ZlibDecoder::new(&archive[start..start + len]).read_to_end(&mut raw)?;
    }
    if raw.len() != 105256 || !raw.starts_with(b"PSIN") {
        return Err("Invalid entry PSIN".into());
    }
    Ok(raw)
}

pub fn overlays(vi: &Path, aircraft: bool, rhd: bool) -> Result<[Vec<u8>; 2]> {
    let archive = stock(vi)?;
    Ok([
        extend(&stock_layouts(&archive)?, 9, |b| {
            if aircraft {
                for (_, donor, name) in PAIRS {
                    add_layout(b, donor, name, &CANOPY, 2, 2)?;
                }
            }
            if rhd {
                add_layout(b, CAR_LAYOUT, RHD, &FRONT, 7, 13)?;
            }
            Ok(())
        })?,
        extend(&stock_entries(&archive)?, 4, |b| {
            if aircraft {
                add_entries(b, CANOPY[0])?;
            }
            if rhd {
                for pair in FRONT {
                    add_entries(b, pair)?;
                }
            }
            Ok(())
        })?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn source_layout_uses_same_type_stock_poses_and_keeps_the_donor() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let native = doc.model_layouts();
        for (donor, layout, reference) in [
            ("double", "LAYOUT_BIKE_SCOOTER", "ragno"),
            ("carbonrs", "layout_bike_dirt", "sanchez"),
            ("double", "LAYOUT_BIKE_SPORT", "double"),
            ("maverick", "LAYOUT_HELI_SWIFT", "swift"),
        ] {
            let key = u(doc.model(reference).unwrap().1, 256);
            assert_eq!(key, j(layout));
            let original = doc.model(donor).unwrap().1.to_vec();
            let name = format!("import_{layout}");
            doc.insert(donor, &name, false)?;
            let mut expected = doc.model(&name).unwrap().1.to_vec();
            for invalid in ["", "LAYOUT_NOT_IN_VI", "LAYOUT_PLANE_JUMBO"] {
                assert_eq!(register_source(&mut doc, &name, &native, invalid)?, None);
                assert_eq!(doc.model(&name).unwrap().1, expected);
            }
            put(&mut expected, 256, key);
            assert_eq!(register_source(&mut doc, &name, &native, layout)?, Some(key));
            assert_eq!(doc.model(&name).unwrap().1, expected);
            assert_eq!(doc.model(donor).unwrap().1, original);
        }
        Ok(())
    }

    #[test]
    fn loose_name_selects_native_layout_stream() {
        assert_eq!(
            j(FILE.strip_suffix(".zmt").unwrap()),
            j("vehiclelayoutinfo/transportinfo")
        );
        assert_eq!(h("vehiclelayoutinfo/transportinfo"), 0xc122178df15cf272);
        assert_eq!(
            j(ENTRY_FILE.strip_suffix(".zmt").unwrap()),
            j("vehicleentrypointinfo/transportinfo")
        );
        assert_eq!(h("vehicleentrypointinfo/transportinfo"), 0xa8bc476c1ae5890c);
    }

    #[test]
    #[ignore = "requires a local 1.0.2.1 transport archive"]
    fn native_layouts_keep_access_and_each_new_pair_has_reversed_animations() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let archive = stock(&vi)?;
        let old = stock_layouts(&archive)?;
        let [new, entries] = overlays(&vi, true, true)?;
        let stock = stock_entries(&archive)?;
        assert_eq!(
            &entries[80..80 + u(&stock, 12) as usize],
            &stock[80..80 + u(&stock, 12) as usize]
        );
        let entry = |key| {
            entries[80..80 + u(&entries, 12) as usize]
                .chunks_exact(88)
                .find(|p| u(p, 8) == key)
                .unwrap()
        };
        for seat in 0..2 {
            let e = entry(j(ENTRY_NAMES[seat]));
            assert_eq!(&e[16..36], &entry(STOCK_ENTRIES[seat])[16..36]);
            assert_eq!(u(e, 36), 2 - seat as u32);
            assert_eq!(u(e, 44), u(entry(STOCK_ENTRIES[1 - seat]), 44));
        }
        let (mut src, mut dst) = (160usize, 160usize);
        for i in 0..9 {
            let n = u(&old, 12 + 16 * i) as usize;
            let m = u(&new, 12 + 16 * i) as usize;
            if i != 8 {
                assert_eq!(&old[src..src + n], &new[dst..dst + n]);
            }
            src += n.next_multiple_of(16);
            dst += m.next_multiple_of(16);
        }
        assert_eq!(
            dst as u32,
            u32::from_be_bytes(new[4..8].try_into().unwrap())
        );
        assert_eq!(&old[src..old.len() - 12], &new[dst..new.len() - 12]);
        let seats = |b: &[u8], hash| {
            let start = 160 + (u(b, 12) as usize).next_multiple_of(16);
            let row = b[start..start + u(b, 28) as usize]
                .chunks_exact(160)
                .find(|r| u(r, 8) == hash)
                .unwrap();
            assert_eq!(loc(q(row, 16)).0, 7);
            let start7 = 160
                + (0..6)
                    .map(|i| (u(b, 12 + i * 16) as usize).next_multiple_of(16))
                    .sum::<usize>();
            let pos = start7 + loc(q(row, 16)).1;
            b[pos..pos + u16at(row, 24) * 32].to_vec()
        };
        let points = |b: &[u8], hash| {
            let size = u(b, 12) as usize;
            let start = 160 + size.next_multiple_of(16);
            let row = b[start..start + u(b, 28) as usize]
                .chunks_exact(160)
                .find(|row| u(row, 8) == hash)
                .unwrap();
            let pos = 160 + loc(q(row, 32)).1;
            let mut links = vec![];
            for p in b[pos..pos + u16at(row, 40) * 24].chunks_exact(24) {
                let access = start + (u(b, 28) as usize).next_multiple_of(16) + loc(q(p, 8)).1;
                links.push((q(p, 0), b[access..access + u16at(p, 16) * 8].to_vec()));
            }
            links
        };
        for (_, donor, name) in PAIRS {
            let before = points(&old, donor);
            assert_eq!(before, points(&new, donor));
            let pair = points(&new, j(name));
            assert_eq!(pair.len(), 2);
            for i in 0..2 {
                assert_eq!(pair[i].0 as u32, j(ENTRY_NAMES[1 - i]));
                assert_eq!(pair[i].0 >> 32, before[i].0 >> 32);
                assert_eq!(pair[i].1.len(), 8);
                assert_eq!(u(&pair[i].1, 0), u(&before[i].1, 0));
                assert_eq!(u(&pair[i].1, 4), u(&before[1 - i].1, 4));
            }
            let mut expected = seats(&old, donor);
            assert_eq!(expected, seats(&new, donor));
            expected.truncate(64);
            for seat in expected.chunks_exact_mut(32) {
                seat[8..24].fill(0);
            }
            assert_eq!(seats(&new, j(name)), expected);
        }
        let before = points(&old, CAR_LAYOUT);
        assert_eq!(before, points(&new, CAR_LAYOUT));
        let after = points(&new, j(RHD));
        assert_eq!(after.len(), 13);
        assert_eq!(&after[4..11], &before[4..11]);
        for (first, ids, names) in FRONT {
            for side in 0..2 {
                let role = 1 - side;
                let (link, access) = &after[first + side];
                let (original, old_access) = &before[first + side];
                assert_eq!(*link as u32, j(names[role]));
                assert_eq!(link >> 32, original >> 32);
                assert_eq!(u(access, 0), u(old_access, 0));
                assert_eq!(u(access, 4), u(&before[first + role].1, 4));
                let e = entry(*link as u32);
                assert_eq!(&e[16..36], &entry(ids[role])[16..36]);
                assert_eq!(u(e, 36), 1 + side as u32);
                assert_eq!(u(e, 44), u(entry(ids[side]), 44));
            }
        }
        let mut expected = seats(&old, CAR_LAYOUT);
        assert_eq!(expected, seats(&new, CAR_LAYOUT));
        for seat in expected.chunks_exact_mut(32).take(2) {
            seat[8..24].fill(0);
        }
        assert_eq!(seats(&new, j(RHD)), expected);
        Ok(())
    }
}
