"""Bay 01 building surfaces and text for the game's construction trailer."""
import json
import os
from pathlib import Path
import struct
import sys
import textwrap
import unicodedata
import zlib
from xml.etree import ElementTree as ET

SDK = Path(__file__).resolve().parents[2] / "work/vise-sdk/scripts"
sys.path[:0] = [str(SDK / "stream-prop"), str(SDK / "stream-texture")]
import mesh
import dgtex
import ttpf
import drawable_write as dw
import stream_prop as prop

# References to adjacent panels in the installed texture stores, left to right.
MURALS = {
    "Race": (0x3FDBB105D956CEB3, 0xD00F69469DA08429),
    "Vice": (0x2AE55B258909C570, 0x4026FE8643929F11, 0xA534893DCC94541E),
}

# Swatches along the lower edge of the pavement atlas. Fixed UVs leave
# room for filtering between the asphalt and solid-painted parts.
COLORS = {
    "wall": (93, 96, 100), "dark": (46, 48, 54), "gold": (171, 118, 30),
    "white": (158, 159, 155), "black": (6, 7, 8), "steel": (37, 39, 41),
    "orange": (193, 69, 12), "led": (255, 236, 18),
}
UV = {k: ((i + .5) / len(COLORS), .9375) for i,k in enumerate(COLORS)}


def pavement():
    import numpy as np
    from PIL import Image
    rng = np.random.default_rng(710)
    # Combine broad binder wear, coarse aggregate and individual chips.
    size = (256, 224)
    def grain(width):
        grid = rng.standard_normal((width*7//8, width)).astype("float32")
        return np.asarray(Image.fromarray(grid).resize(size, Image.Resampling.BICUBIC))

    value = 29 + 4*grain(8) + 4*grain(32) + 8*grain(128) + 13*grain(256)
    value += np.maximum(0, grain(96) - 1.15) * 19
    pixels = np.empty((256, 256, 3), dtype="uint8")
    pixels[:224] = (value[:,:,None] + [-1, 0, 1]).clip(4, 106)
    for i, rgb in enumerate(COLORS.values()):
        pixels[224:, i*32:(i+1)*32] = rgb
    # The donor camera has moulded buttons on its normal map. Give the
    # pavement shallow aggregate relief and leave the swatches flat.
    normals = np.full_like(pixels, (128,128,255))
    slope = np.gradient(value, axis=1).clip(-32,32)
    normals[:224, :, 0] = 128 + slope
    normals[:224, :, 1] = 128 + slope*.55
    return Image.fromarray(pixels), Image.fromarray(normals)


def bc1(image):
    # Opaque four-colour BC1 for a nearly monochrome road and flat swatches.
    # Older versions of Pillow silently save uncompressed RGB for DXT1.
    import numpy as np
    rgb = np.asarray(image, dtype=np.int32)
    blocks = rgb.reshape(image.height//4,4,image.width//4,4,3).transpose(0,2,1,3,4).reshape(-1,16,3)
    def packed(c):
        r,g,b = ((c * [31,63,31] + 127)//255).T
        return (r<<11) | (g<<5) | b
    hi, lo = packed(blocks.max(axis=1)), packed(blocks.min(axis=1))
    brightness = blocks.sum(axis=2)
    delta = brightness - brightness.min(axis=1, keepdims=True)
    span = np.maximum(1, delta.max(axis=1, keepdims=True))
    indices = np.array([1,3,2,0])[np.rint(3*delta/span).astype(int)]
    indices[hi == lo] = 0
    bits = (indices << (2*np.arange(16))).sum(axis=1)
    return np.stack([hi | (lo<<16), bits], axis=1).astype("<u4").tobytes()


def panel_blocks(root, group, key):
    """Read the installed wall's BC1 levels without a lossy re-encode."""
    import numpy as np
    path = root / group / f"ttdb_{group}_{key & 7}_7.ttpf"
    pool = ttpf.read_pool_directory(path)
    record = pool["records"][pool["index_of"][key]]
    info = ttpf.descriptor_fields(record)
    if tuple(info[k] for k in ("width","height","mips","format","mode")) != (1024,1024,9,72,4):
        raise ValueError("Incompatible mural texture")
    layout = ttpf.Layout(1024,1024,9,72,4096)
    start = info["base"]
    if start is None:
        raise ValueError("Missing mural data")
    data = bytearray()
    with path.open("rb") as stream:
        for c in pool["chunks"]:
            if not start <= c["va"] < start + layout.size:
                continue
            if c["codec"] != 8 or c["va"] != start+len(data):
                raise ValueError("Unexpected wall texture storage")
            stream.seek(c["off"])
            data.extend(zlib.decompress(stream.read(c["end"]-c["off"])))
    if len(data) != layout.size:
        raise ValueError("Incomplete wall texture")
    pattern = ttpf.PATTERNS_4K[3]
    # Use the stock 512 px level and smaller for each quadrant.
    for level in layout.levels[1:]:
        # Invert the SDK's block swizzle into rows for the combined atlas.
        x = np.arange(level.across)
        y = np.arange(level.down)[:,None]
        a = np.array([ttpf._part(pattern, i+level.tile_x, True) for i in range(level.across)])
        b = np.array([ttpf._part(pattern, i+level.tile_y, False) for i in range(level.down)])
        tiles = x//layout.tile_across + y//layout.tile_down * (level.stored_across//layout.tile_across)
        offsets = level.offset + tiles*layout.tile + (a | b[:,None])
        yield np.frombuffer(data, dtype="V8")[offsets//8]


def atlas_levels(surface, panels):
    import numpy as np
    # Bottom right contains the existing pavement chart repeated at its
    # native resolution. The other three quadrants fit whole wall panels.
    for i in range(9):
        side = max(4,256 >> i)
        road = np.frombuffer(bc1(surface.resize((side,side))),dtype="V8").reshape(side//4,side//4)
        n = 256 >> i
        blocks = np.tile(road, (n//len(road),)*2)
        if n > 1:
            half = n//2
            for j, panel in enumerate(panels):
                row,col = divmod(j,2)
                blocks[row*half:(row+1)*half,col*half:(col+1)*half] = next(panel)
        yield blocks.tobytes()


def texture(game, scratch, mural=None):
    # Only the donor's own colour and bump slots reliably stream in this bay.
    surface, normals = pavement()
    root = game / "data/ttdb"
    panels = None
    if mural:
        group = "maps" if mural == "Race" else "terrain"
        panels = [panel_blocks(root, group, key) for key in MURALS[mural]]
    write_map(root / "weapons/ttdb_weapons.ttpf", 0xE017892000799099, 72,
              surface, scratch / "mods/textures/vw_bay01.dgtex", panels)
    write_map(root / "props/ttdb_props_1_3.ttpf", 0x4F0E7BD68C5AD561, 71,
              normals, scratch / "mods/textures/vw_bay01_normal.dgtex", [] if mural else None)


def write_map(path, key, fmt, surface, destination, panels=None):
    pool = ttpf.read_pool_directory(path)
    rel = dgtex.pool_rel_from_path(path, None)
    record = pool["records"][pool["index_of"][key]]
    info = ttpf.descriptor_fields(record)
    if (info["width"], info["height"], info["format"], info["mips"]) != (256,256,fmt,7):
        raise ValueError("Unexpected surface template")
    if panels is not None:
        # Width/height minus one and nine resident levels. Leave the
        # streamed level count at zero and use the 64 KiB tile layout.
        record = struct.pack("<4I", 1023 | (1023 << 14) | (9 << 28),
                             (fmt << 3) | (1 << 21), 0, 0)
        info = ttpf.descriptor_fields(record)
        levels = list(atlas_levels(surface, panels))
    else:
        levels = [bc1(surface.resize((256 >> i,)*2)) for i in range(7)]
    tile = ttpf.tile_for_mode(info["mode"])
    layout = ttpf.Layout(info["width"], info["height"], info["mips"], fmt, tile)
    data = layout.tiled(levels)
    if panels is not None:
        pieces = [len(data)]
    else:
        pieces = ttpf.template_pieces(pool, record, len(data)) or ttpf.level_pieces(layout)
    dgtex.write_dgtex(destination, action=dgtex.REPLACE,
                      key=key, record=record, align=tile, pool_rel=rel, data=data, pieces=pieces)


def paint_wall(bay, mural):
    bay.uv = [(.5+u/4,.5+v/4) for u,v in bay.uv]
    count = len(MURALS[mural])
    width = 4.85 if count == 2 else 4.1
    height = 3.72
    profile = [(0,0)]
    for joint in (.8,1.6,2.4):
        profile.extend([(joint-.006,0),(joint,-.004),(joint+.006,0)])
    profile.append((height,0))
    for i in range(count):
        for (z0,y0),(z1,y1) in zip(profile,profile[1:]):
            corners = []
            for u,y,z in ((0,y0,z0),(1,y0,z0),(1,y1,z1),(0,y1,z1)):
                x = (count/2-i-u)*width
                uv = ((i%2+.002+.996*u)/2, (i//2+.002+.996*(1-z/height))/2)
                corners.append(bay.vert((x,y-9.76,z),(0,1,(y0-y1)/(z1-z0)),uv))
            bay.quad(*corners)


def floor(scale):
    surface = mesh.Mesh()
    # Alternate mirrored tiles so the grain meets exactly at each joint.
    n = round(12*scale)
    step = 20*scale/n
    for i in range(n):
        for j in range(n):
            corners = []
            for a,b in ((0,0),(1,0),(1,1),(0,1)):
                x, y = (i+a-n/2)*step, (j+b-n/2)*step
                uv = ((8+1008*((i+a)%2))/1024, (8+880*((j+b)%2))/1024)
                corners.append(surface.vert((x,y,0), (0,0,1), uv))
            surface.quad(*corners)
    return surface


def drawable(donor, shape):
    result = dw.transplant(donor, *prop.DEFAULT_DR_FLAGS, [shape], 0, [150,180,210,250])
    return dw.share_textures(result, prop.PALETTE_SHADER, 0, [dw.DIFFUSE_TEX, dw.SPECULAR_TEX])


def imported_identifier(base):
    # Older installed packages can predate rvr-identifier.json. Only use
    # metadata from a matching Workshop import, never the donor vehicle.
    if not os.environ.get("LOCALAPPDATA"):
        return {}
    src = Path(os.environ["LOCALAPPDATA"]) / "local.rageconv.workshop/imports" / base
    try:
        custom = src / "workshop-identifier.json"
        if custom.is_file():
            return json.loads(custom.read_bytes())
        # Some legacy imports have invalid XML after the identifier fields.
        # Stop at the end of the matching label header.
        fields = {"vehicleMakeName": "make", "gameName": "model"}
        with (src / "vehicles.meta").open("rb") as stream:
            match, labels = False, {}
            for _, node in ET.iterparse(stream):
                text = (node.text or "").strip()
                if node.tag == "modelName":
                    match, labels = text.casefold() == base.casefold(), {}
                elif match and node.tag in fields:
                    labels[fields[node.tag]] = "" if text.lower() == "null" else text
                if match and (len(labels) == len(fields) or node.tag == "Item"):
                    return labels
    except (OSError, ET.ParseError, ValueError):
        pass
    return {}


def legend(folder):
    path = folder / "rvr-identifier.json"
    base = folder.name.removesuffix("_gta5")
    data = json.loads(path.read_bytes()) if path.exists() else imported_identifier(base)
    model = base.replace("_", " ")
    def line(text, fallback):
        value = " ".join((text or "").split()) or fallback
        return "".join(c for c in unicodedata.normalize("NFKD", value.upper())
                       if not unicodedata.combining(c))
    return line(data.get("make"), "UNKNOWN"), line(data.get("model"), model)


def sign_message(rows):
    # The sign has one text slot and four rows of about 13 characters.
    # It wraps at spaces and displays newline formatting codes literally.
    make, model = rows
    if len(model) > 13:
        model = model.removeprefix(make + " ")
    def fit(text):
        # The stock dot font only has a limited repertoire. Keep workshop
        # metadata out of control sequences and never send an empty word.
        line = "".join(c if c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .-'" else " "
                       for c in text.replace("_", " "))
        line = " ".join(line.split()) or "UNKNOWN"
        return line
    make, model = fit(make), fit(model)
    lines = textwrap.wrap(make, 13, max_lines=2, placeholder="...")
    lines.extend(textwrap.wrap(model, 13, max_lines=4-len(lines), placeholder="..."))
    return "".join(line + " " * max(1, round(1.5*(14-len(line)))) for line in lines).rstrip()
