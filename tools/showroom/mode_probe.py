"""Offline ProgramName round trip. No game archive is written or installed."""

import argparse
from hashlib import sha256
from pathlib import Path
import subprocess


def build(cli, source, output):
    original = source.read_bytes()
    if sha256(original).hexdigest() != "f09ef97f79431f25271d3bd9e4e0979752fb4719be4fd1983e53f7f2dbd5dcb4":
        raise ValueError("Expected the 1.0.2.1 game mode resource 0x91f070250db46f8f")

    def metadata(*args):
        return subprocess.run([cli, "meta", *args], check=True, stdout=subprocess.PIPE).stdout

    # Generic PSO serialization can be lossy. Use the existing layout and
    # require a byte-identical unmodified round trip before accepting an edit.
    output.mkdir(parents=True, exist_ok=False)
    xml = metadata("to-xml", source, "--anyway")
    selector = b"<ProgramName>Story000</ProgramName>"
    if xml.count(selector) != 1:
        raise ValueError("Missing or ambiguous mode program")
    baseline = output / "original.xml"
    baseline.write_bytes(xml)
    check = output / "roundtrip.pso"
    metadata("from-xml", baseline, check, "--like", source)
    if check.read_bytes() != original:
        raise ValueError("Unedited mode did not round-trip exactly")

    target = output / "candidate.xml"
    target.write_bytes(xml.replace(selector, b"<ProgramName>vw_bay_boot</ProgramName>"))
    candidate = output / "candidate.pso"
    metadata("from-xml", target, candidate, "--like", source)
    data = candidate.read_bytes()
    if len(data) != len(original) or data[0x38:0x3c] != bytes.fromhex("15 71 4a 18"):
        raise ValueError("Unexpected ProgramName encoding")
    # Only the program selector and the existing CHKS field may differ.
    for start, stop in ((0, 0x38), (0x3c, 0x500), (0x504, len(data))):
        if data[start:stop] != original[start:stop]:
            raise ValueError("Unexpected metadata change")
    result = metadata("to-xml", candidate, "--anyway")
    if result not in (target.read_bytes(), xml.replace(selector, b"<ProgramName>hash_184A7115</ProgramName>")):
        raise ValueError("The edited mode did not read back as expected")
    print("Offline selector verified. No script, session or game mode was installed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("openrage_cli", type=Path)
    parser.add_argument("mode_resource", type=Path)
    parser.add_argument("new_directory", type=Path)
    args = parser.parse_args()
    build(args.openrage_cli, args.mode_resource, args.new_directory)
