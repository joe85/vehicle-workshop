"""Build the native Bay 01 map test with local Workshop and VISE assets."""
import struct, zlib, hashlib, math, argparse
import scenery
from pathlib import Path
from xml.etree import ElementTree as ET

# Build into a new scratch directory. Never modify an installed map or runner.
parser = argparse.ArgumentParser()
parser.add_argument("game", type=Path)
parser.add_argument("output", type=Path)
parser.add_argument("--fleet", action="store_true")
parser.add_argument("--mural", choices=scenery.MURALS)
args = parser.parse_args()
# Fleet runs need room to turn a 16 m helicopter and pull the lens back.
scale = 2.5 if args.fleet else 1
w = args.output.resolve()
w.mkdir(parents=True, exist_ok=False)
import mesh, rsc8, map_types as meta
from rhash import joaat, mm3_64

game = args.game
out = w / "mods/stream"


def read(offset, size, sha):
    with (game / "levels.rpf").open("rb") as f:
        f.seek(offset)
        data = bytearray()
        while len(data) < size:
            at = f.tell()
            raw = f.read(size + 65536)
            dec = zlib.decompressobj()
            chunk = dec.decompress(raw, size + 1)
            if not dec.eof or not chunk or len(chunk) > size:
                raise ValueError(hex(at))
            data.extend(chunk)
            f.seek((at + len(raw) - len(dec.unused_data) + 15) & ~15)
        if len(data) != size or hashlib.sha256(data).hexdigest() != sha:
            raise ValueError("Unexpected game version")
        return data


# Local unencrypted resources pinned to GTA VI 1.0.2.1.
mp = read(
    0x57B204000 + 0xA9C010,
    0x5B00,
    "80f941cf2d87133e5dcd42a42e6d1ffd11e0e86ac1c3a56f9aa57d3dd34736e7",
)
dr = read(
    0x10083E8000 + 0x198010,
    0x17B10,
    "8889e8337ccc65ce6a00e4323aebbffafe09c01989eda6349f3153627502b7de",
)
typ = read(
    0x1009AD4000 + 0x1010,
    0xB0000,
    "526138731e9a0b957205a81d0009cf285dbbeaa093d238bb3b25009bb1e38cdb",
)
scenery.texture(game, w, args.mural)
# The map references this archetype directly. No runtime object spawner.
room = "vw_bay01"
bay = scenery.floor(scale)


def box(mat, x, y, z, a, b, c):
    bay.extend(mesh.box((scale*x, scale*y, z), (scale*a, scale*b, c), scenery.UV[mat]))


box("dark", -10, -10, -0.2, 10, 10, -0.02)
for s in [-1, 1]:
    box("wall", s * 10 - 0.1, -10, 0, s * 10 + 0.1, 10, 7)
    box("dark", -10, s * 10 - 0.1, 0, 10, s * 10 + 0.1, 7)
    box("gold", -10, s * 9.85 - 0.04, 0.45, 10, s * 9.85 + 0.04, 0.55)
    box("gold", s * 9.85 - 0.04, -10, 0.45, s * 9.85 + 0.04, 10, 0.55)
    for x in range(-9, 10, 3):
        if s > 0 or abs(x) > 3:
            box("white", x - 0.06, s * 9.8 - 0.04, 1, x + 0.06, s * 9.8 + 0.04, 6.7)
        box("dark", s * 9.8 - 0.04, x - 0.06, 0, s * 9.8 + 0.04, x + 0.06, 7)
    box("white", s * 3.2 - 0.045, -7, 0, s * 3.2 + 0.045, 2, 0.004)
for z in (1.7, 4.7):
    box("gold", -2, 9.6, z, -0.35, 9.78, z + 0.30)
for x in (-2, -0.65, 1.1):
    box("gold", x, 9.6, 1.7, x + 0.3, 9.78, 5)
box("gold", 0.65, 9.6, 4.7, 1.4, 9.78, 5)
box("gold", 0.6, 9.6, 1.7, 1.9, 9.78, 2.0)
beams = (-9, -5.4, -1.8, 1.8, 5.4, 9)
for y in beams:
    box("dark", -10, y - 0.13, 6.7, 10, y + 0.13, 7)
    box("white", -8, y - 0.09, 6.62, 8, y + 0.09, 6.7)


def write_prop(name, shape):
    addon = out / "addon"
    addon.mkdir(parents=True, exist_ok=True)
    (addon / f"{name}.zdr").write_bytes(scenery.drawable(dr, shape))
    t = meta.Meta(meta.make(typ, scenery.prop.DEFAULT_MODEL, name))
    a = t.where(meta._find(t, meta._archetypes(t)[1], name))
    lo, hi = shape.bounds()
    center = [(x+y)*.5 for x,y in zip(lo, hi)]
    for field, values in dict(
        bbMin=lo, bbMax=hi, bsCentre=center,
        bsRadius=(math.dist(center, hi)+.1,), lodDist=(200,), hdTextureDist=(180,),
    ).items():
        struct.pack_into("<%df" % len(values), t.s, a + t.field("CBaseArchetypeDef", field), *values)
    (addon / f"{name}.ztyp").write_bytes(rsc8.resource(t.s, b"", 0, 3))


if args.mural:
    scenery.paint_wall(bay, args.mural)
write_prop(room, bay)
write_prop("vw_neon01", mesh.read_obj(Path(__file__).with_name("assets") / "Workshop.obj", scenery.UV))
m = meta.Meta(mp)
# Reuse an unparented CEntityDef, preserving the stock array and LOD links.
p = m.blocks[3][2]
if p != 0x60 or m.u16(p + 0x5C) != 0xFFFF or m.u64(0x2470) != 0xF7FE3C8F0050D615:
    raise ValueError("Unexpected map layout")
struct.pack_into("<4fQ", m.s, p + 16, 0, 0, 0, 1, mm3_64(room))
struct.pack_into("<3fI", m.s, p + 56, -6414, 4122, 36, joaat(room))
struct.pack_into("<f", m.s, p + 96, 180)
(out / "tw10_06_hd_11_68_100.zmap").write_bytes(rsc8.resource(m.s, b"", 0, 3))
# Only reduce the environment list. Other manifests still load normally.
with (game / "common.rpf").open("rb") as archive:
    archive.seek(0x12A000)
    data = zlib.decompressobj().decompress(archive.read(65536), 37392)
if (
    hashlib.sha256(data).hexdigest()
    != "a140c4006cee2e3465c8d2fc04dc9d9a1b745ea57e0c8fcad56cbfddcd54b716"
):
    raise ValueError("Unexpected area.meta")
area = ET.fromstring(data)
lst = area.find("fileList")
print("Region files before", len(lst))
for el in list(lst):
    if "/tw10/" not in el.findtext(
        "filename"
    ) and "low_poly_collisions" not in el.findtext("filename"):
        lst.remove(el)
print("Region files after", len(lst))
areaPath = out.parent / "common/data/levels/americas/area.meta"
areaPath.parent.mkdir(parents=True, exist_ok=True)
ET.ElementTree(area).write(areaPath, encoding="utf-8", xml_declaration=True)

# Use an existing single-child box mesh as layout template. Its 11 box
# polygons reference 44 unique quantized corners, in three BVH leaves.
b = read(
    0x55CCD8000 + 0x1DE07010,
    0x560,
    "e04fd3108a71636e43c8c26c28844c6cdda681fd77a6c2ca835b028208b26e81",
)


def vec(at, xyz):
    struct.pack_into("<3f", b, at, *xyz)


boxes = [
    (-10, -10, -0.2, 10, 10, 0),
    (-10.1, -10, 0, -9.9, 10, 7),
    (9.9, -10, 0, 10.1, 10, 7),
    (-10, -10.1, 0, 10, -9.9, 7),
    (-10, 9.9, 0, 10, 10.1, 7),
]
for y in beams:
    boxes.append((-10, y - 0.13, 6.62, 10, y + 0.13, 7))
centre = (-6414, 4122, 39.4)
boxes = [(scale*x, scale*y, z, scale*a, scale*d, c) for x,y,z,a,d,c in boxes]
span = (10.12*scale, 10.12*scale, 3.62)
low = [c - r for c, r in zip(centre, span)]
high = [c + r for c, r in zip(centre, span)]
quantum = [r / 32767 for r in span]
for bound in (0, 0xB0):
    struct.pack_into("<f", b, bound + 20, math.hypot(*span))
    for offset, xyz in [(32, high), (48, low), (64, centre), (80, centre)]:
        vec(bound + offset, xyz)
for offset, xyz in [
    (0x140, quantum),
    (0x150, centre),
    (0x3C0, low),
    (0x3D0, high),
    (0x3E0, centre),
    (0x3F0, [1 / x for x in quantum]),
    (0x400, quantum),
]:
    vec(offset, xyz)


def quantized(x, y, z):
    return tuple(round(d / q) for d, q in zip((x, y, z - 3.4), quantum))


used = set()
for i, bounds in enumerate(boxes):
    indices = struct.unpack_from("<4H", b, 0x314 + 16 * i)
    for index, axes in zip(indices, [(0, 0, 0), (1, 0, 1), (0, 1, 1), (1, 1, 0)]):
        if index in used or index >= 44:
            raise ValueError("bad corner")
        used.add(index)
        point = [bounds[j + 3 * axis] for j, axis in enumerate(axes)]
        struct.pack_into("<3h", b, 0x200 + 6 * index, *quantized(*point))
# Bounds for the root node, left branch and its two leaves, then right leaf.
for i, (start, end) in enumerate([(0, 11), (0, 7), (0, 3), (3, 7), (7, 11)]):
    group = boxes[start:end]
    qmin = quantized(*(min(box[k] for box in group) for k in range(3)))
    qmax = quantized(*(max(box[k] for box in group) for k in range(3, 6)))
    struct.pack_into(
        "<6h", b, 0x430 + i * 16, *(v - 2 for v in qmin), *(v + 2 for v in qmax)
    )
(out / "tw10_06_11.zbn").write_bytes(rsc8.resource(b, b"", 2, 15))
