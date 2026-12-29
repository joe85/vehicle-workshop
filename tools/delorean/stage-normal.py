"""Prepare the normal VISE add-on in a fresh directory without touching live files."""
import argparse
from pathlib import Path
from shutil import copy2


def stage(destination: Path) -> None:
    source = Path(__file__).resolve().parent
    runner = source.parents[1] / "work/bttf-check/runner"
    plugin = runner / "plugins/dmc-fold.asi"
    sounds = sorted((runner / "scripts/dmc").glob("*.wav"))
    if not plugin.is_file() or not {"lift.wav", "thrust.wav"} <= {p.name for p in sounds}:
        raise FileNotFoundError("Prepare the wheel plugin and audio in the private runner first")

    destination.mkdir(parents=True, exist_ok=False)
    scripts = destination / "scripts"
    (scripts / "dmc").mkdir(parents=True)
    (destination / "plugins").mkdir()
    copy2(plugin, destination / "plugins")
    for sound in sounds:
        copy2(sound, scripts / "dmc")
    for name in ("dmc", "spawn", "flight_audio", "cabin", "dmc_fx"):
        code = (source / f"{name}.luau").read_text(encoding="utf-8")
        code = code.replace("isolated VISE", "normal VISE")
        for key, replacement in (("H", "B"), ("J", "O"), ("I", "M")):
            code = code.replace(f'just_pressed("{key}")', f'just_pressed("{replacement}")')
        code = code.replace('message("DMC-12 online")',
                            'message("B Flight    O Doors    M Cabin    T Arm    Y Date")')
        target = name if name.startswith("dmc") else f"dmc_{name}"
        (scripts / f"{target}.luau").write_text(code, encoding="utf-8", newline="\r\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    stage(parser.parse_args().destination)
