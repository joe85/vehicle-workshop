"""Rebuild the two boot experiment manifest sets offline. Never launches a game."""

import argparse
import hashlib
from pathlib import Path
import zlib
from xml.etree import ElementTree as ET


ARCHIVES = {
    "common": "common.rpf",
    "story000": "pack/story000/story000.rpf",
    "story000_bvh": "pack/story000_bvh4/story000_bvh4.rpf",
    "bvhpack": "pack/core_bvh4/core_bvh4.rpf",
}

# Unencrypted XML entries in 1.0.2.1. Each tuple gives the mount, path,
# archive offset, stored length and XML length. Validate all before writing.
SOURCES = [
    ("common", "data/levels/americas/area.meta", 0x12A000, 1520, 37391),
    ("common", "data/levels/americas/gameshapes.meta", 0x12F000, 496, 12069),
    ("common", "data/levels/americas/interiors.meta", 0x130000, 896, 22612),
    ("common", "data/levels/americas/ip.meta", 0x131000, 1088, 16503),
    ("common", "data/levels/americas/navmesh.meta", 0x143000, 320, 3170),
    ("common", "data/levels/americas/terrain_island_01.meta", 0x1B0000, 3536, 112315),
    ("common", "setup2.xml", 0x64D000, 704, 2912),
    ("story000", "changesets/ccs_story000_environment.meta", 0x3E30E6460, 448, 1299),
    ("story000", "changesets/ccs_story000_script.meta", 0x3E30E9730, 432, 854),
    ("story000", "changesets/ccs_story000_scriptdata.meta", 0x3E30E98E0, 448, 827),
    ("story000", "changesets/ccs_story000_terrain.meta", 0x3E30EA000, 752, 17242),
    ("story000_bvh", "changesets/ccs_story000_environment_bvh.meta", 0x340, 448, 800),
    ("story000_bvh", "changesets/ccs_story000_terrain_bvh.meta", 0x1000, 672, 14426),
    ("bvhpack", "include/xbsx_corebvh_rpfs.meta", 0x1EE970000, 5776, 157888),
]
DIGEST = "f0e57f934d01a8df1c6c7defc8b86e50646bec80802adddc72e0778de6d2228b"


def read_xml(archive, offset, stored, size):
    with archive.open("rb") as stream:
        stream.seek(offset)
        raw = stream.read(stored)
    xml = bytearray()
    while len(xml) < size:
        page = zlib.decompressobj()
        chunk = page.decompress(raw, size - len(xml) + 1)
        if not page.eof or not chunk or len(xml) + len(chunk) > size:
            raise ValueError(f"Unexpected XML at {archive.name} + {offset:#x}")
        xml.extend(chunk)
        used = len(raw) - len(page.unused_data)
        raw = raw[(used + 15) & ~15:]
    return xml


def reduce_list(path, root):
    if path.name == "setup2.xml":
        group = root.find(".//Item[NameHash='GROUP_GAMEMODE_STORY000']/ContentChangeSets")
        ET.SubElement(group, "Item").text = "core_script_basic"
        return
    files = root.find("fileList")
    for item in list(files):
        name = item.findtext("filename", "")
        if path.name == "area.meta" and name.endswith(("/tw10_metadata.rpf", "/tw10_merged.rpf")):
            continue
        if path.parts[0] == "bvhpack":
            if "/tw10/" in name or ("/map/" not in name and "/interiors/" not in name):
                continue
        files.remove(item)


def build(game, output):
    docs = {}
    digest = hashlib.sha256()
    for mount, name, offset, stored, size in SOURCES:
        data = read_xml(game / ARCHIVES[mount], offset, stored, size)
        digest.update(data)
        docs[Path(mount) / name] = data
    if digest.hexdigest() != DIGEST:
        raise ValueError("Manifest set differs from the tested game build")

    output.mkdir(parents=True, exist_ok=False)
    for path, data in docs.items():
        root = ET.fromstring(data)
        reduce_list(path, root)
        # The control leaves the two stock story script lists in effect.
        variants = ["basic"] if path.name.startswith("ccs_story000_script") else ["basic", "control"]
        for variant in variants:
            target = output / variant / path
            target.parent.mkdir(parents=True, exist_ok=True)
            ET.ElementTree(root).write(target, encoding="utf-8", xml_declaration=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    build(args.game, args.new_output)
    print("Offline comparison only. The basic configuration crashed on startup. See BOOT.md.")
