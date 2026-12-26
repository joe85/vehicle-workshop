"""Provision the existing 1.0.2.1 Workshop bank registration from a supplied REL.

Only the registered bank name and opaque name sections are retained locally.
This tool neither modifies the game nor installs sound or vehicle records.
"""
import argparse
import hashlib
import struct
import zipfile
from pathlib import Path

TABLE = "sounds_common.dat166.rel"
SIZE = 15_577_552
TABLE_SHA = "0a319c30b4853d7e6ae0968eea0d723bbd323e7e82a0ca3475d63e355ff345a2"
PROFILE_SHA = "625600c33dceb22cd2bb64b72b442207c29c9cf9ee7a3c28cb7d5267821d809b"
PACK = b"vw_engine_f66199cbbddcd0ba"


def load_table(source):
    if source.suffix.lower() == ".zip":
        with zipfile.ZipFile(source) as archive:
            matches = [i for i in archive.infolist()
                       if Path(i.filename).name == TABLE and i.file_size == SIZE]
            if len(matches) != 1:
                raise ValueError(f"Expected one registered {TABLE}")
            with archive.open(matches[0]) as stream:
                return stream.read(SIZE + 1)
    with source.open("rb") as stream:
        return stream.read(SIZE + 1)


def provision(source, references):
    data = load_table(source)
    if hashlib.sha256(data).hexdigest() != TABLE_SHA:
        raise ValueError("Unrecognized registration table for 1.0.2.1")

    def after(offset):
        return offset + 4 + struct.unpack_from("<I", data, offset)[0]

    start = after(4)
    profile = PACK + b"\n" + data[start:after(after(start))]
    if hashlib.sha256(profile).hexdigest() != PROFILE_SHA:
        raise ValueError("Invalid registration profile")
    references.mkdir(parents=True, exist_ok=True)
    path = references / "engine-bank.dat"
    if path.exists():
        if path.read_bytes() != profile:
            raise ValueError(f"Refusing to replace a different profile at {path}")
    else:
        with path.open("xb") as output:
            output.write(profile)
    print(f"Verified engine bank registration at {path}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Registered REL or ZIP containing it")
    parser.add_argument("references", type=Path, help="Workshop 1.0.2.1 reference directory")
    args = parser.parse_args()
    provision(args.source, args.references)
