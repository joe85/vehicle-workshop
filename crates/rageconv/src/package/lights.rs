//! A vehicle archetype carries a second set of light positions, independent
//! of the drawable skeleton. Both copies of the registry need the same data.
use super::*;
use rageconv::convert::signals::Beams;
use rageconv::convert::emergency::light_type;
type Point = [f32; 3];
pub(super) type Positions = BTreeMap<String, Point>;
/// Points in front of the lamps that have a surface.
pub(super) type Strips = BTreeMap<String, Vec<Point>>;
const MAX_STRIP: usize = rageconv::skeleton::derive::LAMP_POINT_MOST;
/// Lamps that glow evenly with the light of their joint.
pub(super) type Glowing = std::collections::BTreeSet<String>;

/// Everything a package says about its lamps.
#[derive(Default)]
pub(super) struct Lamps {
    pub(super) police: bool,
    pub(super) positions: Positions,
    pub(super) strips: Strips,
    pub(super) glowing: Glowing,
    pub(super) halogen: bool,
}

impl Lamps {
    pub(super) fn from_manifest(ini: &str) -> Result<Self> {
        let mut positions = from_manifest(ini)?;
        let police = ini.lines().take_while(|line| *line != "[files]").any(|line| line == "police = true");
        positions.retain(|name, _| police || light_type(name).is_none());
        let strips = strips_from_manifest(ini, &positions)?;
        let glowing = glowing_from_manifest(ini, &positions)?;
        let halogen = ini.lines().filter_map(|s| s.split_once('='))
            .any(|(k, v)| k.trim() == "halogen_fade" && v.trim() == "true");
        Ok(Self { positions, strips, glowing, halogen, police })
    }
}

/// Value for lamps that glow evenly, as on nearly every stock car with such lamps. The game multiplies the surface that
/// the light is spread over by it.
const EVEN_LEVEL: f32 = 1.;

const ROAD: &[&str] = &[
    "headlight_l",
    "headlight_r",
    "headlight_hi_l",
    "headlight_hi_r",
    "indicator_lf",
    "indicator_rf",
    "indicator_lr",
    "indicator_rr",
    "taillight_l",
    "taillight_r",
    "taillight_m",
    "taillight_m1",
    "brakelight_l",
    "brakelight_r",
    "brakelight_m",
    "brakelight_m1",
    "brakelight_m2",
    "reversinglight_l",
    "reversinglight_r",
    "reversinglight_m",
    "reversinglight_m1",
    "indicator_lm",
    "indicator_rm",
    "indicator_lm1",
    "indicator_rm1",
    "drlight_lf",
    "drlight_rf",
    "platelight",
    "platelight1",
];

fn valid(p: &Point) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 1000.) && p.iter().any(|x| x.abs() > 0.001)
}

// The two inner lamps are sometimes exported as extras.
fn inner_pair(src: &Positions) -> Option<[&'static str; 2]> {
    let [mut left, mut right] = ["extralight_1", "extralight_2"];
    if src.get(left)?[0] > src.get(right)?[0] {
        std::mem::swap(&mut left, &mut right);
    }
    let adjacent = |p: Point, h: Point| {
        valid(&p)
            && p[0] * h[0] > 0.
            && p[0].abs() < h[0].abs()
            && (p[0] - h[0]).abs() < 0.28
            && (p[1] - h[1]).abs() < 0.15
            && (p[2] - h[2]).abs() < 0.08
    };
    ((src[left][0] + src[right][0]).abs() < 0.05
        && adjacent(src[left], *src.get("headlight_l")?)
        && adjacent(src[right], *src.get("headlight_r")?))
    .then_some([left, right])
}

/// Places for the high beam of a car whose donor has separate joints for it. If the car has lamps for it, they already
/// have such joints (see `place_signals`).
pub(super) fn high_beams(
    src: &Positions,
    has: impl Fn(&str) -> bool,
) -> Option<rageconv::skeleton::derive::HighBeams> {
    let sides = ["l", "r"];
    if !sides.iter().all(|s| has(&format!("headlight_hi_{s}"))) {
        return None;
    }
    let extras = inner_pair(src);
    let mut beams = rageconv::skeleton::derive::HighBeams::default();
    for (i, side) in sides.iter().enumerate() {
        let hi = format!("headlight_hi_{side}");
        let low = src
            .get(&format!("headlight_{side}"))
            .or_else(|| src.get(&format!("headlight_{side}f")))?;
        if !valid(low) || low[0] * [-1., 1.][i] <= 0. {
            return None;
        }
        beams.glass[i] = has(&format!("{hi}_glass"));
        beams.points[i] = if let Some(p) = src.get(&hi).filter(|p| valid(p)) {
            *p
        } else if let Some(pair) = extras {
            src[pair[i]]
        } else {
            *low
        };
    }
    Some(beams)
}

pub(super) fn resolve(mut src: Positions) -> Positions {
    src.retain(|name, p| {
        let light = name == "interiorlight"
            || light_type(name).is_some()
            || name.starts_with("platelight")
            || name.starts_with("marker_")
            || name.starts_with("foglight_")
            || name.starts_with("indicator_")
            || name.starts_with("headlight_")
            || name.starts_with("drlight_")
            || name.starts_with("taillight_")
            || name.starts_with("brakelight_")
            || name.starts_with("reversinglight_");
        light && valid(p)
    });
    src
}

// An absent entry is an older package. Re-register it unchanged until rebuilt.
fn from_manifest(ini: &str) -> Result<Positions> {
    let Some(value) = ini
        .lines()
        .filter_map(|s| s.split_once('='))
        .find_map(|(k, v)| (k.trim() == "lamp_positions").then_some(v.trim()))
    else {
        return Ok(Positions::new());
    };
    let lamps: Positions = serde_json::from_str(value)?;
    if resolve(lamps.clone()) != lamps {
        return Err("Invalid vehicle lamp positions".into());
    }
    Ok(lamps)
}

/// Strips of the resolved lamps.
pub(super) fn resolve_strips(mut src: Strips, lamps: &Positions) -> Strips {
    src.retain(|name, points| {
        lamps.contains_key(name) && (1..=MAX_STRIP).contains(&points.len()) && points.iter().all(valid)
    });
    src
}

/// A light type that a car needs, and the stock types that light the same lamps.
pub(super) struct LightType {
    pub(super) id: u32,
    pub(super) family: &'static [u32],
    /// The donor may keep its own type of the family.
    pub(super) any: bool,
}

/// The headlights of cars and trucks. The types of a row shine alike. They have one lamp for both beams, a lamp for each
/// beam that goes off with it, and lamps for each beam of which that of the low beam stays on with the high beam.
const HEADLIGHTS: [[u32; 3]; 5] = [
    [0xf9d9cf8d, 0x468a453e, 0x8cdc649f],
    [0x5aebf57a, 0x8f20161a, 0x60aac6de],
    [0x4fcd970c, 0xd5f3c569, 0x6f4252fa],
    [0xd736058e, 0xcc41456d, 0xf145db0b],
    [0xc46244b3, 0x1e8ea06a, 0xe1d3ef8d],
];
/// The cool white ones, for cars with daytime lights. All 24 stock vehicles with them have such lights. It is a choice:
/// 50 other stock vehicles with daytime lights have warmer headlights.
const LED_HEADLIGHTS: [u32; 3] = HEADLIGHTS[3];
/// Halogen headlights (like stock Sultan) with gradual bulb fade-in/fade-out.
const HALOGEN_HEADLIGHTS: [u32; 3] = HEADLIGHTS[0];

/// What a car needs to light its lamps.
#[derive(Default)]
pub(super) struct Lighting<'a> {
    pub(super) levels: Vec<(&'a str, f32)>,
    pub(super) types: Vec<LightType>,
    /// Light types that the car must not have.
    pub(super) unwanted: &'static [u32],
    pub(super) blinking: Option<Blinking>,
    /// The beams that the car has lamps for.
    beams: Beams,
    daytime: bool,
    halogen: bool,
}

impl Lighting<'_> {
    /// The type for the headlights of the car in place of `id` from its donor. Other types stay as they are.
    pub(super) fn headlight(&self, id: u32) -> u32 {
        let Some(own) = HEADLIGHTS.into_iter().find(|row| row.contains(&id)) else { return id };
        let [shared, _, both] = if self.halogen {
            HALOGEN_HEADLIGHTS
        } else if self.daytime {
            LED_HEADLIGHTS
        } else {
            own
        };
        match self.beams {
            Beams::None => id,
            Beams::Low => shared,
            Beams::LowAndHigh => both,
        }
    }
}

/// Which front lamps blink: two entries, left and right, in the feature list of a car. Daytime lights next to front
/// signals stay on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Blinking {
    Signals,
    Daytime,
}

impl Blinking {
    /// On 135 of the 180 stock vehicles with a light type for front signals, and on none with blinking daytime strips.
    const SIGNALS: [u32; 2] = [0x5923cf00, 0xe2a609c8];
    /// On 14 of the 18 stock vehicles with daytime lights but no light type for front signals.
    const DAYTIME: [u32; 2] = [0x6e7d7998, 0x35c1ea40];

    /// The feature list `ids` with the entries for these lamps. A donor without either has another way to blink. It
    /// keeps that for front signals.
    pub(super) fn apply(self, mut ids: Vec<u32>) -> Vec<u32> {
        let (from, to) = match self {
            Blinking::Signals => (Self::DAYTIME, Self::SIGNALS),
            Blinking::Daytime => (Self::SIGNALS, Self::DAYTIME),
        };
        for (old, new) in from.into_iter().zip(to) {
            let known = ids.contains(&new);
            match ids.iter().position(|id| *id == old) {
                Some(i) if !known => ids[i] = new,
                Some(i) => _ = ids.remove(i),
                None if !known && self == Blinking::Daytime => ids.push(new),
                None => {}
            }
        }
        ids
    }
}

/// All light types of the game for stop lamps, by what they light. The LED ones go with evenly glowing lamps.
const STOPS: &[u32] = &[
    0xde96c561, 0x75a1f609, 0x0db39fa1, 0x2c8e4080, 0x20816ac1, 0xd482efc2, 0xf2e669b9, 0xd347021b, 0xe10f5983,
    0xd81a091d, 0xbc809569, 0xb0ee652a,
];
/// LED stop lamps with joints of their own.
const OWN_STOPS: u32 = 0x75a1f609;
/// LED stop lamps on the joints of the tail lamps.
const TAIL_STOPS: u32 = 0x2c8e4080;
/// Halogen stop lamps (gradual fade-in/fade-out, as on stock Sultan).
const HALOGEN_STOP: u32 = STOPS[0];
const HIGH_STOPS: &[u32] = &[0xee242f0a, 0xdbf83090, 0xc15521f8, 0x86eb1167];
const HIGH_LED_STOP: u32 = 0xee242f0a;
const HALOGEN_HIGH_STOP: u32 = HIGH_STOPS[1];
const TAILS: &[u32] = &[
    0x93c5cfcd, 0x2e0e0ec9, 0x63ac267d, 0xd5a76d61, 0x7ba9fe70, 0xd84428db, 0x6b9a1add, 0xd98599ca, 0xf59269c9,
];
const LED_TAILS: u32 = 0x2e0e0ec9;
const HALOGEN_TAIL: u32 = TAILS[0];
const SIGNALS: &[u32] = &[
    0x251c2940, 0x9d5ebd3a, 0x870c2e0f, 0xbdb01b77, 0xbc4c9f31, 0x6ff06648, 0xa98dffab, 0xab3d3396,
];
const REAR_SIGNALS: u32 = 0x251c2940;
const MIDDLE_SIGNALS: u32 = 0x57b2dfc6;
const FRONT_SIGNALS: &[u32] = &[0xae7de710, 0x83204734, 0x1c9f6816];
const HALOGEN_FRONT_SIGNAL: u32 = FRONT_SIGNALS[1];
/// Lights of daytime strips. They differ in colour.
const DAYTIME: &[u32] = &[0xf7da74a0, 0xe43a5b78, 0x54ff11ab];
const REVERSING: &[u32] = &[0x9b80dbf4, 0x370f2290, 0xc8e4b5d0];

pub(super) fn lighting(glowing: &Glowing, halogen: bool) -> Lighting<'_> {
    let any = |names: &[&str]| names.iter().any(|n| glowing.contains(*n));
    let mut types = vec![];
    let mut need = |wanted: bool, id: u32, family: &'static [u32], any: bool| {
        if wanted {
            types.push(LightType { id, family, any });
        }
    };
    let tails = any(&["taillight_l", "taillight_r"]);
    // The outer tail lamps only have their light when the car brakes with them.
    let own = any(&["brakelight_l", "brakelight_r"]);
    let stops = tails || own || any(&["brakelight_m1", "brakelight_m2"]);
    let stop_id = if halogen {
        HALOGEN_STOP
    } else if tails && !own {
        TAIL_STOPS
    } else {
        OWN_STOPS
    };
    need(stops, stop_id, STOPS, false);
    need(tails, if halogen { HALOGEN_TAIL } else { LED_TAILS }, TAILS, false);
    need(any(&["brakelight_m"]), if halogen { HALOGEN_HIGH_STOP } else { HIGH_LED_STOP }, HIGH_STOPS, false);
    need(any(&["indicator_lr", "indicator_rr"]), REAR_SIGNALS, SIGNALS, !halogen);
    let middle = ["indicator_lm", "indicator_rm", "indicator_lm1", "indicator_rm1"];
    need(any(&middle), MIDDLE_SIGNALS, &[MIDDLE_SIGNALS], true);
    let reversing = ["reversinglight_l", "reversinglight_r", "reversinglight_m", "reversinglight_m1"];
    need(any(&reversing), REVERSING[0], REVERSING, !halogen);
    let daytime = any(&["drlight_lf", "drlight_rf"]);
    let signals = any(&["indicator_lf", "indicator_rf"]);
    need(daytime, DAYTIME[0], DAYTIME, true);
    need(signals, if halogen { HALOGEN_FRONT_SIGNAL } else { FRONT_SIGNALS[0] }, FRONT_SIGNALS, !halogen);
    let blinking = match (signals, daytime) {
        (true, _) => Some(Blinking::Signals),
        (false, true) => Some(Blinking::Daytime),
        (false, false) => None,
    };
    // The game would put them into the headlights.
    let unwanted = if blinking == Some(Blinking::Daytime) { FRONT_SIGNALS } else { &[] };
    // Keep the timing and intensity of the common siren controller.
    let levels = glowing.iter().filter(|n| light_type(n).is_none()).map(|name| (name.as_str(), EVEN_LEVEL)).collect();
    let beams = if any(&["headlight_hi_l", "headlight_hi_r"]) {
        Beams::LowAndHigh
    } else if any(&["headlight_l", "headlight_r"]) {
        Beams::Low
    } else {
        Beams::None
    };
    Lighting { levels, types, unwanted, blinking, beams, daytime, halogen }
}

/// Only lamps with a known place can glow.
pub(super) fn resolve_glowing(mut src: Glowing, lamps: &Positions) -> Glowing {
    src.retain(|name| lamps.contains_key(name));
    src
}

/// Absent in packages from Workshop 0.1.5 and older.
fn glowing_from_manifest(ini: &str, lamps: &Positions) -> Result<Glowing> {
    let value = ini.lines().filter_map(|s| s.split_once('=')).find_map(|(k, v)| (k.trim() == "glowing_lamps").then_some(v));
    let Some(value) = value else { return Ok(Glowing::new()) };
    let glowing: Glowing = serde_json::from_str(value.trim())?;
    if resolve_glowing(glowing.clone(), lamps) != glowing {
        return Err("Invalid glowing vehicle lamps".into());
    }
    Ok(glowing)
}

/// Absent in packages from Workshop 0.1.5 and older.
fn strips_from_manifest(ini: &str, lamps: &Positions) -> Result<Strips> {
    let Some(value) = ini
        .lines()
        .filter_map(|s| s.split_once('='))
        .find_map(|(k, v)| (k.trim() == "lamp_strips").then_some(v.trim()))
    else {
        return Ok(Strips::new());
    };
    let strips: Strips = serde_json::from_str(value)?;
    if resolve_strips(strips.clone(), lamps) != strips {
        return Err("Invalid vehicle lamp strips".into());
    }
    Ok(strips)
}

/// The lamp whose place each light takes. Existing slots only: a shared high/low beam or combined rear cluster should
/// stay at its own side of the car if it has no separate joint.
fn targets(lamps: &Positions) -> HashMap<u32, &str> {
    let mut points: HashMap<_, _> = lamps.keys().map(|name| (j(name), name.as_str())).collect();
    for side in ["l", "r"] {
        let named = |name: String| lamps.get_key_value(&name).map(|(name, _)| name.as_str());
        let lamp = |prefix: &str| named(format!("{prefix}_{side}"));
        let head = lamp("headlight").or_else(|| named(format!("headlight_{side}f")));
        let rear = lamp("taillight").or_else(|| lamp("brakelight"));
        let front_signal = named(format!("indicator_{side}f")).or_else(|| named(format!("drlight_{side}f")));
        for (role, p) in [
            (format!("headlight_hi_{side}"), head),
            (format!("headlight_{side}"), head),
            (format!("headlight_{side}f"), head),
            (format!("drlight_{side}f"), head),
            (format!("indicator_{side}f"), head),
            (format!("indicator_{side}r"), rear),
            (format!("taillight_{side}"), rear),
            (format!("brakelight_{side}"), rear),
            (format!("reversinglight_{side}"), rear),
            (format!("marker_{side}s"), front_signal.or(head)),
            (format!("marker_{side}s1"), rear),
            (format!("foglight_{side}f"), head),
        ] {
            if let Some(p) = p {
                points.entry(j(&role)).or_insert(p);
            }
        }
    }
    if lamps.contains_key("platelight") {
        points.entry(j("platelight1")).or_insert("platelight");
    }
    points
}

const BANK: usize = 272;
const ARCHETYPE: u32 = 0x35113883;

// Each bank begins with 16 control bytes followed by 16 records.
// Low 7 hash bits identify an occupied lane. The next bits select the bank.
// Each record names a contiguous range of (x,y,z,phase) samples.
fn relocate(
    points: &mut Vec<u8>,
    map: &mut Vec<u8>,
    lamps: &Positions,
    strips: &Strips,
    road: bool,
) -> Result<usize> {
    let banks = map.len() / BANK;
    if !banks.is_power_of_two() || banks * BANK != map.len() || points.len() % 16 != 0 {
        return Err("Invalid light table size".into());
    }
    let wanted = targets(lamps);
    let mut seen = HashSet::new();
    let mut entries = vec![];
    for (group, b) in map.chunks_exact(BANK).enumerate() {
        for (lane, row) in b[16..].chunks_exact(16).enumerate() {
            if b[lane] == 0x80 {
                continue;
            }
            let hash = u(row, 0);
            let first = u16at(row, 8);
            let count = u16at(row, 10);
            // A full home bank can spill into the next bank, wrapping at
            // the end. Reject displaced entries if their home still has space.
            let home = (hash as usize >> 7) & (banks - 1);
            let overflow = group == (home + 1) % banks
                && map[home * BANK..home * BANK + 16].iter().all(|&c| c < 128);
            if b[lane] != (hash & 127) as u8
                || (home != group && !overflow)
                || count == 0
                || first + count > points.len() / 16
                || !seen.insert(hash)
            {
                return Err("Invalid light sample range or key".into());
            }
            entries.push(<[u8; 16]>::try_from(row)?);
            let Some(p) = wanted.get(&hash).map(|&name| lamps[name]) else {
                continue;
            };
            let range = &mut points[first * 16..(first + count) * 16];
            // Translate multi-sample strips as a unit. Keep their spacing,
            // sample count and fourth component intact.
            for axis in 0..3 {
                let off = axis * 4;
                let center = range
                    .chunks_exact(16)
                    .map(|v| f32::from_bits(u(v, off)) as f64)
                    .sum::<f64>()
                    / count as f64;
                for sample in range.chunks_exact_mut(16) {
                    let delta = f32::from_bits(u(sample, off)) as f64 - center;
                    put(sample, off, ((p[axis] as f64 + delta) as f32).to_bits());
                }
            }
        }
    }
    let original = entries.len();
    if road {
        let emergency = lamps.keys().map(String::as_str).filter(|n| light_type(n).is_some());
        for name in ROAD.iter().copied().chain(emergency) {
            // Every stock car has tail lamps. Without any, use the place of the brake lamps.
            let shared = || name.starts_with("taillight_").then(|| lamps.get(*wanted.get(&j(name))?)).flatten();
            let Some(&p) = lamps.get(name).or_else(shared) else { continue };
            if !seen.insert(j(name)) {
                continue;
            }
            let mut row = [0; 16];
            put(&mut row, 0, j(name));
            row[8..10].copy_from_slice(&u16::try_from(points.len() / 16)?.to_le_bytes());
            row[10] = 1;
            for value in [p[0], p[1], p[2], 0.5] {
                points.extend(value.to_le_bytes());
            }
            entries.push(row);
        }
    }
    let added = entries.len() - original;
    if !strips.is_empty() {
        // A light that takes the place of another lamp only needs one of its points.
        let place = |hash: u32| {
            let name = *wanted.get(&hash)?;
            let strip = strips.get(name)?;
            Some(if j(name) == hash { &strip[..] } else { &strip[..1] })
        };
        let old = std::mem::take(points);
        for row in &mut entries {
            let (first, count) = (u16at(&row[..], 8), u16at(&row[..], 10));
            let start = u16::try_from(points.len() / 16)?;
            let count = match place(u(&row[..], 0)) {
                Some(strip) => {
                    for (i, p) in strip.iter().enumerate() {
                        // Evenly spaced phases, as in the stock tables.
                        let phase = (i as f32 + 0.5) / strip.len() as f32;
                        for value in [p[0], p[1], p[2], phase] {
                            points.extend(value.to_le_bytes());
                        }
                    }
                    strip.len()
                }
                None => {
                    points.extend(&old[first * 16..(first + count) * 16]);
                    count
                }
            };
            row[8..10].copy_from_slice(&start.to_le_bytes());
            row[10..12].copy_from_slice(&u16::try_from(count)?.to_le_bytes());
        }
    }
    if added > 0 || !strips.is_empty() {
        let mut size = banks.max(1);
        loop {
            let mut next = vec![0; size * BANK];
            for b in next.chunks_exact_mut(BANK) {
                b[..16].fill(0x80);
            }
            let fits = entries.iter().all(|e| {
                let hash = u(e, 0) as usize;
                let off = ((hash >> 7) & (size - 1)) * BANK;
                let Some(lane) = next[off..off + 16].iter().position(|&c| c == 128) else {
                    return false;
                };
                next[off + lane] = (hash & 127) as u8;
                let start = off + 16 + 16 * lane;
                next[start..start + 16].copy_from_slice(e);
                true
            });
            if fits {
                *map = next;
                break;
            }
            if size >= 16 {
                return Err("Too many vehicle lamp keys".into());
            }
            size *= 2;
        }
    }
    Ok(added)
}

pub(super) fn place(
    blocks: &mut [(u32, Vec<u8>)],
    base: usize,
    lamps: &Lamps,
    road: bool,
) -> Result<()> {
    // Only touch the freshly appended private copies. Never follow a pointer
    // into the donor or another vehicle in the shared document.
    let arch = blocks.len() - 1;
    let (ty, row) = &blocks[arch];
    if *ty != ARCHETYPE || row.len() != 176 || arch <= base {
        return Err("Missing vehicle archetype".into());
    }
    let (pos, a) = loc(q(row, 120));
    let (keys, b) = loc(q(row, 168));
    if !(base < pos && pos < keys && keys < arch)
        || a != 0
        || b != 0
        || blocks[pos].0 != 0x34
        || blocks[pos].1.len() != u(row, 112) as usize * 16
        || blocks[keys].1.len() != u(row, 160) as usize * BANK
    {
        return Err("Unexpected vehicle light layout".into());
    }
    let (left, right) = blocks.split_at_mut(keys);
    let points = &mut left[pos].1;
    let map = &mut right[0].1;
    let added = relocate(points, map, &lamps.positions, &lamps.strips, road)?;
    if added == 0 && lamps.strips.is_empty() {
        return Ok(());
    }
    let n = (points.len() / 16) as u32;
    let groups = (map.len() / BANK) as u32;
    let row = &mut blocks[arch].1;
    let total = u(row, 164) + added as u32;
    put(row, 112, n);
    put(row, 116, n);
    put(row, 160, groups);
    put(row, 164, total);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot<'a>(points: &'a [u8], map: &[u8], name: &str) -> &'a [u8] {
        let h = j(name);
        let off = ((h as usize >> 7) & (map.len() / BANK - 1)) * BANK;
        let b = &map[off..off + BANK];
        for k in 0..16 {
            let start = 16 + k * 16;
            if b[k] == (h & 127) as u8 && u(b, start) == h {
                let p = u16at(b, start + 8) * 16;
                return &points[p..p + 16 * u16at(b, start + 10)];
            }
        }
        panic!("missing lamp {name}")
    }

    #[test]
    fn high_beams_follow_donor_and_preserve_shared_and_authored_lamps() {
        let mut src = Positions::from([
            ("headlight_l".into(), [-0.6, 2., 0.4]),
            ("headlight_r".into(), [0.6, 2., 0.4]),
            ("extralight_1".into(), [0.44, 2.04, 0.41]),
            ("extralight_2".into(), [-0.44, 2.04, 0.41]),
        ]);
        assert!(high_beams(&src, |n| n == "headlight_hi_l").is_none());
        let pair = high_beams(&src, |_| true).unwrap();
        assert_eq!(pair.points, [src["extralight_2"], src["extralight_1"]]);
        src.insert("headlight_hi_l".into(), [-0.5, 2., 0.4]);
        let pair = high_beams(&src, |_| true).unwrap();
        assert_eq!(pair.points, [src["headlight_hi_l"], src["extralight_1"]]);
        src.remove("headlight_hi_l");
        src.get_mut("extralight_2").unwrap()[2] = 0.05;
        let shared = high_beams(&src, |n| !n.ends_with("_glass")).unwrap();
        assert_eq!(shared.glass, [false; 2]);
        assert_eq!(shared.points, [src["headlight_l"], src["headlight_r"]]);
    }

    #[test]
    #[ignore = "set BEAM_YFT and BEAM_DONOR for a car and a native dual-beam donor"]
    fn high_beam_mounts_survive_translation() -> Result<()> {
        use rageconv::skeleton::derive::{derive_with_lights, lamp_points, worlds_any};
        let donor = vehicle::native(&fs::read(std::env::var_os("BEAM_DONOR").unwrap())?)?;
        let input = rageconv::gta5::read_yft(std::env::var_os("BEAM_YFT").unwrap())?;
        let d = &input.fragment.drawable;
        let rig = d.skeleton.as_ref().unwrap();
        let points = lamp_points(d, rig)?
            .into_iter()
            .map(|(n, p)| (n, p.map(|x| x as f32)))
            .collect();
        let pair = high_beams(&points, |n| donor.contains_key(n)).unwrap();
        let (out, _) = derive_with_lights(rig, "native", Some(d), None, None, Some(pair))?;
        let translated = rageconv::skeleton::translate::translate_skeleton(&out, None, None)?;
        let bones = &translated.skeleton.bones;
        let worlds = worlds_any(bones)?;
        for (i, side) in ["l", "r"].into_iter().enumerate() {
            let name = format!("headlight_hi_{side}");
            let j = bones.iter().position(|b| b.name == name).unwrap();
            assert_eq!(bones[j].tag as u32, donor[&name].0);
            assert!((0..3).all(|k| (worlds[j][k][3] - pair.points[i][k] as f64).abs() < 1e-4));
            if pair.glass[i] {
                let glass = format!("{name}_glass");
                assert!(bones
                    .iter()
                    .any(|b| b.name == glass && b.parent == j as i64));
            }
        }
        Ok(())
    }

    #[test]
    fn a_shared_cluster_never_overrides_real_lamps() -> Result<()> {
        let p = [-0.75, -2., 0.6];
        let brake = [-0.45, -2., 0.6];
        let inputs = Positions::from([
            ("taillight_l".into(), p),
            ("brakelight_l".into(), brake),
            ("reversinglight_r".into(), [0.25, -2., 0.5]),
            ("brakelight_m".into(), [0.; 3]),
            ("chassis".into(), p),
        ]);
        let lamps = resolve(inputs);
        assert_eq!(lamps.len(), 3);
        let mapped = targets(&lamps);
        assert_eq!(lamps[mapped[&j("brakelight_l")]], brake);
        assert_eq!(lamps[mapped[&j("indicator_lr")]], p);
        assert_eq!(mapped[&j("reversinglight_r")], "reversinglight_r");
        assert_eq!(
            from_manifest(&format!("[package]\nlamp_positions = {}", json!(lamps)))?,
            lamps
        );
        assert!(from_manifest("[package]\nroof = fixed")?.is_empty());
        assert!(from_manifest("lamp_positions = {\"brakelight_l\":[0,0,0]}").is_err());
        Ok(())
    }

    #[test]
    fn cabin_uses_only_existing_mount_samples_and_preserves_phase() -> Result<()> {
        let p = [0., 0.125, 1.];
        let lamps = resolve(Positions::from([
            ("interiorlight".into(), p),
            ("interiorlight_glass".into(), p),
            ("doorlight_lf".into(), p),
        ]));
        assert_eq!(lamps, Positions::from([("interiorlight".into(), p)]));
        assert_eq!(
            from_manifest(&format!("lamp_positions = {}", json!(lamps)))?,
            lamps
        );
        let mut map = vec![0; BANK];
        map[..16].fill(0x80);
        let mut data = vec![];
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 0);
        assert!(data.is_empty());
        let hash = j("interiorlight");
        assert_eq!(hash, 0x55b8ffb2);
        map[0] = (hash & 127) as u8;
        put(&mut map, 16, hash);
        map[26] = 2;
        data.extend(
            [0.25f32, -0.2, 0.6, 0.25, 0., -0.2, 0.6, 0.75]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 0);
        assert_eq!(
            words(&data)
                .into_iter()
                .map(f32::from_bits)
                .collect::<Vec<_>>(),
            [0.125, 0.125, 1., 0.25, -0.125, 0.125, 1., 0.75]
        );
        Ok(())
    }

    #[test]
    fn overflow_requires_a_full_home_bank() {
        let mut points = vec![0; 17 * 16];
        let mut map = vec![0; BANK * 2];
        map[..16].fill(128);
        for i in 0..17 {
            let bank = if i == 16 { 0 } else { BANK };
            let lane = i % 16;
            map[bank + lane] = i as u8;
            let start = bank + 16 + lane * 16;
            put(&mut map, start, 128 + i as u32);
            map[start + 8] = i as u8;
            map[start + 10] = 1;
        }
        let check = |map: &mut Vec<u8>, points: &mut Vec<u8>| {
            relocate(points, map, &Positions::new(), &Strips::new(), true)
        };
        assert_eq!(check(&mut map, &mut points).unwrap(), 0);
        map[BANK] = 128;
        assert!(check(&mut map, &mut points).is_err());
    }

    #[test]
    fn preserve_strip_width_and_phase_and_add_missing_center() -> Result<()> {
        let mut map = vec![0; BANK];
        map[..16].fill(0x80);
        let h = j("taillight_l");
        map[0] = (h & 127) as u8;
        put(&mut map, 16, h);
        map[26] = 2;
        let mut data: Vec<_> = [-0.625f32, -2., 0.1, 0.25, -0.375, -2., 0.1, 0.75]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let lamps = Positions::from([
            ("taillight_l".into(), [-0.75, -2.5, 0.5]),
            ("brakelight_m".into(), [0., -1.5, 0.8]),
        ]);
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 1);
        let strip = slot(&data, &map, "taillight_l");
        assert_eq!(
            words(strip)
                .into_iter()
                .map(f32::from_bits)
                .collect::<Vec<_>>(),
            [-0.875, -2.5, 0.5, 0.25, -0.625, -2.5, 0.5, 0.75]
        );
        let center = slot(&data, &map, "brakelight_m");
        assert_eq!(f32::from_bits(u(center, 8)), 0.8);
        let old = (data.clone(), map.clone());
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 0);
        assert_eq!((&data, &map), (&old.0, &old.1));
        map[26] = 80;
        assert!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true).is_err());
        Ok(())
    }

    #[test]
    fn emergency_positions_require_a_police_package_and_a_native_channel() -> Result<()> {
        let ini = r#"lamp_positions = {"roof_siren1":[0.3,0.1,1.0],"emg_int_r_bar2_siren1":[0.4,-1.3,0.7]}"#;
        assert!(Lamps::from_manifest(&ini.replace("roof_siren1", "roof_siren99")).is_err());
        assert!(Lamps::from_manifest(ini)?.positions.is_empty());
        let lamps = Lamps::from_manifest(&format!("[package]\npolice = true\n{ini}"))?;
        assert_eq!(lamps.positions.len(), 2);
        let (mut map, mut data) = (vec![0; BANK], vec![]);
        map[..16].fill(0x80);
        assert_eq!(relocate(&mut data, &mut map, &lamps.positions, &lamps.strips, true)?, 2);
        for (name, point) in lamps.positions {
            let values: Vec<_> = words(slot(&data, &map, &name)).into_iter().map(f32::from_bits).collect();
            assert_eq!(values[..3], point);
        }
        Ok(())
    }

    #[test]
    fn a_donor_without_tail_lamps_gets_them_at_the_brake_lamps() -> Result<()> {
        let empty = || {
            let mut map = vec![0; BANK];
            map[..16].fill(0x80);
            map
        };
        let brake = [-0.7, -2.3, 0.5];
        let (mut map, mut data) = (empty(), vec![]);
        let lamps = Positions::from([("brakelight_l".into(), brake)]);
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 2);
        let place: Vec<_> = words(slot(&data, &map, "taillight_l")).into_iter().map(f32::from_bits).collect();
        assert_eq!(place[..3], brake);
        // A car without rear lamps gets nothing.
        let (mut map, mut data) = (empty(), vec![]);
        let lamps = Positions::from([("headlight_l".into(), [-0.7, 2., 0.5])]);
        assert_eq!(relocate(&mut data, &mut map, &lamps, &Strips::new(), true)?, 1);
        Ok(())
    }

    #[test]
    fn evenly_glowing_lamps_get_led_lights_and_the_stock_level() {
        let glowing = |names: &[&str]| -> Glowing { names.iter().map(|n| n.to_string()).collect() };
        let ids = |g: &Glowing| lighting(g, false).types.iter().map(|t| t.id).collect::<Vec<_>>();
        assert!(ids(&Glowing::new()).is_empty());
        assert_eq!(ids(&glowing(&["brakelight_l", "brakelight_m", "indicator_lr"])), [OWN_STOPS, HIGH_LED_STOP, REAR_SIGNALS]);
        // Without stop lamps on the body, the tail lamps brake.
        assert_eq!(ids(&glowing(&["taillight_l", "brakelight_m1", "indicator_rm"])), [TAIL_STOPS, LED_TAILS, MIDDLE_SIGNALS]);
        for types in [STOPS, HIGH_STOPS, TAILS, SIGNALS, REVERSING] {
            assert_eq!(types.iter().collect::<HashSet<_>>().len(), types.len());
        }
        let g = glowing(&["brakelight_l", "brakelight_m"]);
        assert_eq!(lighting(&g, false).levels, [("brakelight_l", EVEN_LEVEL), ("brakelight_m", EVEN_LEVEL)]);
        let h_ids = lighting(&glowing(&["taillight_l", "brakelight_l", "brakelight_m", "indicator_lf"]), true)
            .types.iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(h_ids, [HALOGEN_STOP, HALOGEN_TAIL, HALOGEN_HIGH_STOP, HALOGEN_FRONT_SIGNAL]);
    }

    #[test]
    fn front_lamps_blink_like_those_of_a_stock_car() {
        let glowing = |names: &[&str]| -> Glowing { names.iter().map(|n| n.to_string()).collect() };
        let (own, day) = (glowing(&["indicator_lf"]), glowing(&["drlight_lf", "indicator_lm1"]));
        let both = glowing(&["drlight_lf", "headlight_l", "indicator_lf"]);
        let l = lighting(&own, false);
        assert_eq!((l.types[0].id, l.unwanted, l.blinking), (FRONT_SIGNALS[0], &[][..], Some(Blinking::Signals)));
        let l = lighting(&day, false);
        assert_eq!(l.types.iter().map(|t| t.id).collect::<Vec<_>>(), [MIDDLE_SIGNALS, DAYTIME[0]]);
        assert_eq!((l.unwanted, l.blinking), (FRONT_SIGNALS, Some(Blinking::Daytime)));
        // Daytime lights next to front signals don't blink.
        let l = lighting(&both, false);
        assert_eq!(l.types.iter().map(|t| t.id).collect::<Vec<_>>(), [DAYTIME[0], FRONT_SIGNALS[0]]);
        assert_eq!((l.unwanted, l.blinking), (&[][..], Some(Blinking::Signals)));
        assert_eq!(lighting(&Glowing::new(), false).blinking, None);
        // The entries of the donor change in place.
        let ([a, b], [x, y]) = (Blinking::SIGNALS, Blinking::DAYTIME);
        assert_eq!(Blinking::Daytime.apply(vec![1, a, b, 2]), [1, x, y, 2]);
        assert_eq!(Blinking::Signals.apply(vec![1, x, y, 2]), [1, a, b, 2]);
        assert_eq!(Blinking::Daytime.apply(vec![1]), [1, x, y]);
        assert_eq!(Blinking::Signals.apply(vec![1]), [1]);
        assert_eq!(Blinking::Daytime.apply(vec![x, y, a]), [x, y]);
    }

    #[test]
    fn headlights_glow_with_both_beams() {
        let types = |names: &[&str]| {
            let glowing: Glowing = names.iter().map(|n| n.to_string()).collect();
            [0x468a453e, 0xf9d9cf8d, 0x1e8ea06a, DAYTIME[0]].map(|id| lighting(&glowing, false).headlight(id))
        };
        assert_eq!(types(&["taillight_l"]), [0x468a453e, 0xf9d9cf8d, 0x1e8ea06a, DAYTIME[0]]);
        assert_eq!(types(&["headlight_l"]), [0xf9d9cf8d, 0xf9d9cf8d, 0xc46244b3, DAYTIME[0]]);
        assert_eq!(types(&["headlight_l", "headlight_hi_l"]), [0x8cdc649f, 0x8cdc649f, 0xe1d3ef8d, DAYTIME[0]]);
        // Cars with daytime lights get LED headlights whatever the donor has.
        let [led, _, both] = LED_HEADLIGHTS;
        assert_eq!(types(&["drlight_lf"]), [0x468a453e, 0xf9d9cf8d, 0x1e8ea06a, DAYTIME[0]]);
        assert_eq!(types(&["drlight_lf", "headlight_l"]), [led, led, led, DAYTIME[0]]);
        assert_eq!(types(&["drlight_lf", "headlight_l", "headlight_hi_l"]), [both, both, both, DAYTIME[0]]);
        let ids: HashSet<_> = HEADLIGHTS.iter().flatten().collect();
        assert_eq!(ids.len(), HEADLIGHTS.len() * 3);
    }

    #[test]
    fn glowing_lamps_survive_the_manifest() -> Result<()> {
        let lamps = Positions::from([("brakelight_l".to_string(), [-0.7, -2., 0.5])]);
        assert_eq!(glowing_from_manifest("glowing_lamps = [\"brakelight_l\"]", &lamps)?.len(), 1);
        assert!(glowing_from_manifest("[package]", &lamps)?.is_empty());
        assert!(glowing_from_manifest("glowing_lamps = [\"brakelight_r\"]", &lamps).is_err());
        Ok(())
    }

    #[test]
    fn a_strip_replaces_the_single_point_and_leaves_other_lamps_alone() -> Result<()> {
        let mut map = vec![0; BANK];
        map[..16].fill(0x80);
        let mut data = vec![];
        let lamps = Positions::from([
            ("brakelight_l".into(), [-0.6, -2.3, 0.5]),
            ("taillight_l".into(), [-0.7, -2.3, 0.5]),
        ]);
        let row = vec![[-0.5, -2.3, 0.5], [-0.6, -2.3, 0.5], [-0.7, -2.2, 0.5], [-0.8, -2.1, 0.5]];
        let raw = Strips::from([
            ("brakelight_l".into(), row.clone()),
            ("indicator_lr".into(), row.clone()),
            ("taillight_l".into(), vec![]),
        ]);
        let strips = resolve_strips(raw, &lamps);
        assert_eq!(strips, Strips::from([("brakelight_l".into(), row.clone())]));
        assert_eq!(strips_from_manifest(&format!("lamp_strips = {}", json!(strips)), &lamps)?, strips);
        assert!(strips_from_manifest("[package]", &lamps)?.is_empty());
        assert!(strips_from_manifest(&format!("lamp_strips = {}", json!({"x": row})), &lamps).is_err());
        for added in [2, 0] {
            assert_eq!(relocate(&mut data, &mut map, &lamps, &strips, true)?, added);
            assert_eq!(data.len(), 5 * 16);
            let floats = |b: &[u8]| words(b).into_iter().map(f32::from_bits).collect::<Vec<_>>();
            let strip = floats(slot(&data, &map, "brakelight_l"));
            let expected: Vec<f32> = row.iter().zip([0.125, 0.375, 0.625, 0.875]).flat_map(|(p, w)| [p[0], p[1], p[2], w]).collect();
            assert_eq!(strip, expected);
            assert_eq!(floats(slot(&data, &map, "taillight_l")), [-0.7, -2.3, 0.5, 0.5]);
        }
        // The donor has a reversing light. Without such a lamp it goes to one point of the tail lamp.
        map = vec![0; BANK];
        map[..16].fill(0x80);
        let hash = j("reversinglight_l");
        map[0] = (hash & 127) as u8;
        put(&mut map, 16, hash);
        map[26] = 1;
        data = vec![0; 16];
        let strips = Strips::from([("taillight_l".into(), row.clone())]);
        assert_eq!(relocate(&mut data, &mut map, &lamps, &strips, true)?, 2);
        let floats = |b: &[u8]| words(b).into_iter().map(f32::from_bits).collect::<Vec<_>>();
        assert_eq!(floats(slot(&data, &map, "reversinglight_l")), [-0.5, -2.3, 0.5, 0.5]);
        Ok(())
    }

    #[test]
    #[ignore = "set LAMP_YFT to a car with a parented center brake lamp"]
    fn center_light_uses_the_rear_emitter_even_with_an_origin_pivot() -> Result<()> {
        let source = rageconv::gta5::read_yft(std::env::var_os("LAMP_YFT").unwrap())?;
        let d = &source.fragment.drawable;
        let rig = d.skeleton.as_ref().unwrap();
        let (derived, _) =
            rageconv::skeleton::derive::derive_skeleton(rig, "native", Some(d), None)?;
        let positions = rageconv::skeleton::derive::lamp_positions(d, &derived)?;
        let data = rageconv::value::Value::Dict(positions);
        let lamps = resolve(serde_json::from_str(&rageconv::pyjson::dumps(
            &data,
            Some(1),
        ))?);
        let center = lamps["brakelight_m"];
        assert!(center[0].abs() < 0.1 && center[1] < -0.25);
        for side in ["l", "r"] {
            let sign = if side == "l" { -1. } else { 1. };
            for kind in ["taillight", "brakelight", "reversinglight", "headlight"] {
                let name = format!("{kind}_{side}");
                assert!(lamps.get(&name).is_some_and(|p| p[0] * sign > 0.), "{name}");
            }
        }
        eprintln!("Vehicle space {}", json!(lamps));
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR, only reads native registry data"]
    fn lamp_tables_round_trip_in_both_document_layouts() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut shared = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let road: Positions = ROAD
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), [0.3, 1.8, 0.1 + i as f32 / 20.]))
            .collect();
        let mut checked = 0;
        for (name, layout) in layouts() {
            let mut lamps = Lamps { positions: road.clone(), ..Default::default() };
            if layout.group.starts_with("cars_") {
                let dir = vi.join("native").join(&layout.group);
                let body = [
                    dir.join(format!("{name}.zft")),
                    dir.join(format!("hash_{:016x}.zft", h(&name))),
                ]
                .into_iter()
                .find(|p| p.is_file())
                .unwrap();
                if vehicle::native(&fs::read(body)?)?.contains_key("interiorlight") {
                    lamps.positions.insert("interiorlight".into(), [0., 0.125, 1.]);
                }
            }
            let raw = fs::read(vi.join(&layout.registry))?;
            let mut local = Doc::new(
                fs::read(vi.join(&layout.identity))?,
                layout.root,
                layout.used,
            )?;
            let previous = shared.blocks.len();
            let mut tables = vec![];
            for doc in [&mut local, &mut shared] {
                doc.registry(&layout, &name, &raw, &lamps)?;
                let b = &doc.blocks;
                let row = &b.last().unwrap().1;
                let positions = &b[loc(q(row, 120)).0].1;
                let keys = &b[loc(q(row, 168)).0].1;
                assert_eq!(u(row, 112) as usize, positions.len() / 16);
                assert_eq!(
                    u(row, 164) as usize,
                    keys.chunks_exact(BANK)
                        .flat_map(|x| &x[..16])
                        .filter(|&&v| v != 128)
                        .count()
                );
                if layout.group.starts_with("cars_")
                    || matches!(layout.group.as_str(), "motorbikes" | "trucks")
                {
                    for (name, p) in &lamps.positions {
                        let bytes = slot(positions, keys, name);
                        for axis in 0..3 {
                            let avg = bytes
                                .chunks_exact(16)
                                .map(|a| f32::from_bits(u(a, axis * 4)))
                                .sum::<f32>()
                                / (bytes.len() / 16) as f32;
                            assert!((avg - p[axis]).abs() < 1e-5, "{name}");
                        }
                    }
                }
                tables.push((positions.clone(), keys.clone()));
            }
            assert_eq!(tables[0], tables[1]);
            local.flush();
            let reopened = Doc::new(local.data, layout.root, 0)?;
            assert!(reopened.blocks == local.blocks, "private registry {name}");
            assert_eq!(shared.blocks.len() - previous, layout.blocks.len());
            checked += 1;
        }
        shared.flush();
        let reopened = Doc::new(shared.data, 68, 0)?;
        assert!(reopened.blocks == shared.blocks, "shared registry");
        eprintln!("Verified {checked} registry layouts");
        Ok(())
    }
}
