"""Stage the reduced Story000 and map lists in a new Bay 01 build."""

import argparse
from hashlib import sha256
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
from xml.etree import ElementTree as ET

import boot_probe


SOURCE = "62b86e554137b1a01d394c36be07b1ee6fa49c54816d2a0c218c9d81b043d18b"
RESULT = "a4bd402bd65cf666c7dc77ca47680418dc8e7f99b4d3ede0c8e81e7be56e06da"


def trim_minigames(game, output):
    # These map lists are activated separately from the base and story lists.
    docs = {}
    digest = sha256()
    for bvh, area, offset, stored, size in [
        (False, "environment", 0x30501000, 480, 2507),
        (False, "terrain", 0x30503000, 496, 2932),
        (True, "environment", 0x3B1CA40, 464, 1041),
        (True, "terrain", 0x3B1D1B0, 464, 1479),
    ]:
        mount = "shared_minigame000_bvh4" if bvh else "shared_minigame000"
        name = f"ccs_minigame000_{area}{'_bvh' if bvh else ''}.meta"
        data = boot_probe.read_xml(game / "pack" / mount / (mount + ".rpf"), offset, stored, size)
        digest.update(data)
        docs[output / mount / "changesets" / name] = data
    if digest.hexdigest() != "78ecc2b5e7aa5b57e7b14a2008a0cd2bc03311aea9349d1356ed30632b82b0cd":
        raise ValueError("Unexpected minigame map lists")
    for path, data in docs.items():
        root = ET.fromstring(data)
        root.find("fileList").clear()
        path.parent.mkdir(parents=True, exist_ok=True)
        ET.ElementTree(root).write(path, encoding="utf-8", xml_declaration=True)


def trim(program):
    if sha256(program).hexdigest() != SOURCE:
        raise ValueError("Expected the tested Story000 program from 1.0.2.1")
    # The VM entry at 0x51bd4 passes this two-argument, void callback
    # to scriptbase. Keep its enter.x frame and return before it populates
    # the story configuration. Preserve offsets, data and all imports.
    start = 0x180 + 0x4BC0C
    end = start + 20
    # OpenSix Gta6ScriptOpcodes.Encode(ret), followed by nine nop words.
    code = struct.pack("<10H", 25168, *([0] * 9))
    body = program[:start] + code + program[end:]
    # RSC8, version 0x31, no graphics pages.
    resource = struct.pack("<4I", 0x38435352, 0x1F31, len(body) | 3, 1) + body
    if sha256(resource).hexdigest() != RESULT:
        raise ValueError("Trimmed program differs from the tested resource")
    return resource


def build(game, cli, scratch):
    mods = scratch / "mods"
    if not (mods / "stream/addon/vw_bay01.ztyp").is_file():
        raise ValueError("Build the Bay 01 map first")
    target = mods / "stream/story000.zscript"
    if target.exists():
        raise FileExistsError(target)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        program = Path(tmp) / "program"
        subprocess.run([
            cli, "rpf9", "extract", game / "pack/story000/story000_script.rpf",
            program, "0x6f50e302767e8a04", "--entry", "0x047e6e6147fa3186",
            "--exe", game / "game_scarlett_master.exe", "--decrypt",
        ], check=True)
        resource = trim((program / "hash_047e6e6147fa3186").read_bytes())
        lists = Path(tmp) / "lists"
        boot_probe.build(game, lists)
        # Retain both script packages so the shared runtime can start.
        # Leave the original startup groups alone. The old BASIC probe is unnecessary.
        trim_minigames(game, lists / "control")
        shutil.copytree(lists / "control", mods, dirs_exist_ok=True,
                        ignore=shutil.ignore_patterns("setup2.xml"))
        with target.open("xb") as stream:
            stream.write(resource)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path)
    parser.add_argument("openrage_cli", type=Path)
    parser.add_argument("scratch", type=Path)
    args = parser.parse_args()
    build(args.game, args.openrage_cli, args.scratch)
