"""Stage a Workshop car in the private Bay 01 runner and capture its game frames."""
import argparse
import io
import math
import os
from pathlib import Path
import json
import shutil
import subprocess
import sys
import tempfile
import time
import compare
import fleet
import scenery
from datetime import datetime

from PIL import Image, ImageChops, ImageOps

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PROFILE = ROOT / "work/photo-studio"
RUNNER = PROFILE / "runner"
sys.path.insert(0, str(ROOT / "work/vise-sdk/tools/vise-mcp"))
from vise_mcp import DevBridgeClient, DevBridgeHttpError

# Retain Preview's original four filenames, including its three-quarter "rear".
VIEWS = {"quarter": -39, "side": -90, "rear": -141, "front": 0, "straight-rear": 180}
MIRRORS = {"quarter-right": 39, "side-right": 90, "rear-right": 141}
LIGHT_SHOTS = {"taillights": ("straight-rear",), "headlights": ("front",), "lights": ("straight-rear", "front")}


def shot_list(kind, opened=False, shots=None):
    angles = VIEWS | MIRRORS if opened or shots else VIEWS
    if opened and kind != "car":
        return {}
    angles = angles | ({"interior": 0} if kind == "car" else {})
    if shots is None:
        return angles
    names = (v.removeprefix("open-") for v in shots if v.startswith("open-") == opened)
    return {name: angles[name] for name in names if name in angles}


def select_shots(parser, options):
    """Resolve the same camera and lighting choices for preflight and capture."""
    if options.shots is None:
        return None
    names = [s.strip().lower() for s in options.shots.split(",")]
    valid = set(fleet.VIEW_LABELS) | {"open-" + s for s in shot_list("car", True)}
    shots = tuple(dict.fromkeys(v for name in names for v in LIGHT_SHOTS.get(name, (name,))))
    for view in shots:
        if view not in valid:
            parser.error(f"Unknown shot {view!r}. Choose from {', '.join(sorted(valid | LIGHT_SHOTS.keys()))}.")
    if "mural" in shots and (not options.mural or options.model.lower() == "all"):
        parser.error("The mural shot needs one car and -Mural Race or Vice.")
    opened = [v for v in shots if v.startswith("open-")]
    if opened and options.day:
        parser.error("Open-door views require -Night or -Both.")
    if options.both and len(opened) == len(shots):
        parser.error("Include a closed-door shot for daylight or use -Night.")
    if not (options.day or options.both) and (opened or any(n in LIGHT_SHOTS for n in names)):
        options.night = True
    return shots


def stage(model, installed):
    # Workshop supports reinstalling a parked package with no source import.
    # Use only a private empty library so the converter never writes to Workshop.
    mods = RUNNER / "mods"
    vehicles = mods / "stream/vehicles"
    parked = mods / ".workshop/vehicles"
    library = PROFILE / "imports"
    source = Path(installed) / model
    converter = ROOT / "target/release/rageconv.exe"
    refs = Path(os.environ["LOCALAPPDATA"]) / "local.rageconv.workshop/references/1.0.2.1"
    if not (source / "rvr-package.ini").is_file():
        raise ValueError(f"Install {model} in Workshop first. Expected {source}")
    if not converter.is_file() or not refs.is_dir():
        raise ValueError("Build rageconv --release and install a car using Workshop first.")
    for folder in (library, parked, vehicles):
        if folder.resolve() != folder or folder.resolve().is_relative_to(source.resolve()):
            raise ValueError(f"Unexpected photo profile path: {folder}")
        folder.mkdir(parents=True, exist_ok=True)
    if any(library.iterdir()) or any(parked.iterdir()):
        raise ValueError("Expected empty imports and parking folders in the photo runner.")

    def workshop(name, action):
        subprocess.run([converter, "workshop", vehicles, library, name, action, refs],
                       check=True, cwd=ROOT)

    active = list(vehicles.iterdir())
    if len(active) > 1 or any(not p.is_dir() or p.is_symlink() for p in active):
        raise ValueError("Unexpected vehicles in photo runner.")
    # Refresh even when the name is unchanged, so a rebuild is visible next run.
    with tempfile.TemporaryDirectory(dir=PROFILE) as tmp:
        incoming = Path(tmp) / "incoming"
        shutil.copytree(source, incoming)
        if active:
            previous = active[0].name
            workshop(previous, "uninstall")
            (parked / previous).rename(Path(tmp) / "previous")
        incoming.rename(parked / model)
        try:
            workshop(model, "install")
        finally:
            if (parked / model).exists():
                (parked / model).rename(incoming)


def refresh_scenery(game, runner, mural=None):
    # Rebuild from the staged snapshot even on cached profiles. Publish only
    # the photo props and their texture, leaving the boot program alone.
    mods = runner / "mods"
    if mods.resolve() != mods:
        raise ValueError("Unexpected photo profile path")
    with tempfile.TemporaryDirectory(dir=runner.parent) as tmp:
        assets = Path(tmp) / "assets"
        options = ["--fleet"] if runner == fleet.RUNNER else []
        if mural:
            options.extend(["--mural", mural])
        subprocess.run([sys.executable, "-B", HERE / "build.py", game, assets, *options], check=True)
        for part in ("stream/addon", "textures"):
            folder = mods / part
            folder.mkdir(parents=True, exist_ok=True)
            if folder.resolve() != folder:
                raise ValueError("Unexpected scenery path")
            for item in (assets / "mods" / part).iterdir():
                item.replace(folder / item.name)
        tile = "stream/tw10_06_hd_11_68_100.zmap"
        (assets / "mods" / tile).replace(mods / tile)


def framing(angle, dimensions, kind="car", opened=False):
    # RAGE gives box bounds instead of Preview's individual vertices. Use its
    # low pitch, 2:1 crop and fit margins, allowing for perspective at the nose.
    lo, hi = dimensions
    w, length, h = [b - a for a, b in zip(lo, hi)]
    if kind == "aircraft":
        if not (1 < w < 21 and 3 < length < 23 and 1 < h < 6.5):
            raise ValueError(f"Unsupported aircraft bounds: {dimensions}")
    elif not (0.35 < w < 4 and 1.2 < length < 9 and 0.5 < h < 4):
        raise ValueError(f"Unsupported vehicle bounds: {dimensions}")
    s, c = abs(math.sin(math.radians(angle))), abs(math.cos(math.radians(angle)))
    if s < 1e-6:
        s = 0
    width = (s * length + c * w) * (1 - 0.08 * 2 * s * c)
    depth = c * length + s * w
    if kind == "aircraft":
        # The tail can extend much further from the pivot than the nose.
        # Use the largest actual perspective extent, including rotor clearance.
        distance = 26
        height = h / 2 + distance * math.tan(0.105)
        sine, cosine = math.sin(math.radians(angle)), math.cos(math.radians(angle))
        tangent = max(max(abs(x*cosine-y*sine)/1.78,
                          (h/2 + abs(x*sine+y*cosine)*0.105)/0.88)
                      / (distance - x*sine - y*cosine)
                      for x in (lo[0],hi[0]) for y in (lo[1],hi[1]))
        return distance, height, math.degrees(2 * math.atan(tangent * 9 / 8))
    half_height = max(width / 3.46, h / 1.76)
    if opened:
        # Allow for the open door tips beside the cabin. They add span near
        # the middle of the car rather than extending both bumpers.
        span = max(width, 2.05 * w * c + 1.55 * s)
        distance = 12
        tangent = max(span / 3.32, h / 1.65) / (distance - 0.21 * depth)
        return distance, h * 0.46 + distance * math.tan(0.045), math.degrees(2 * math.atan(tangent * 9 / 8))
    # 16:9 vertical FOV before the center crop. Stay inside the north wall.
    tangent = math.tan(0.231 / 2)
    near_edge = depth * (0.37 if not s else 0.16)
    distance = 11.8 if kind == "bike" else min(12.5, half_height / tangent + near_edge)
    tangent = half_height / (distance - near_edge)
    # The scripted camera clamps very narrow fields to 2*atan(0.1).
    fov = max(11.5, math.degrees(2 * math.atan(tangent * 9 / 8)))
    aim = h * (0.42 if not s else 0.48)
    if kind == "bike":
        # Stay at the verified head-on camera height for every heading.
        # A higher camera can cull the whole room on a narrow bike shot.
        aim = h * 0.42
    # Short, tall cars (e.g. the Willys) can also cull the room from the
    # side. Use the same camera height and clearance as the head-on shot.
    if kind == "car" and (not s or (distance < 10 and h / 1.76 >= width / 3.46)):
        # Keep the bay visible and leave clearance above the roof for the
        # board. Close end-on cameras can cause the room to be culled.
        distance = max(distance, 11.5)
        fov = max(13.1, math.degrees(2*math.atan(half_height*9/8/(distance-near_edge))))
        aim = h * .42 + .14
    return distance, aim + distance * math.tan(0.045), fov


def center_offset(angle, dimensions):
    # Camera faces south. Rotate the center of asymmetric bounds with the car,
    # then leave extra room on the end nearest the lens in three-quarter views.
    lo, hi = dimensions
    s, c = math.sin(math.radians(angle)), math.cos(math.radians(angle))
    return (lo[0] + hi[0]) * 0.5 * c - (lo[1] + hi[1]) * 0.5 * s - s*c*0.05*(hi[1]-lo[1])


def select_frame(frames):
    # Prefer an actual game frame with fewer transient particles in front
    # of the car. Count pixels that disagree with BOTH other frames.
    a, b, c = (im.convert("L") for im in frames)
    ab = ImageChops.difference(a, b)
    bc = ImageChops.difference(b, c)
    ac = ImageChops.difference(a, c)
    pairs = [(ab, ac), (ab, bc), (ac, bc)]
    scores = [sum(ImageChops.darker(x, y).histogram()[40:]) for x, y in pairs]
    return frames[scores.index(min(scores))]


class BayError(RuntimeError):
    """A new spawn is unsafe until the previous request is accounted for."""


def photo_root(night):
    base = ROOT / "work/showroom-photos"
    return base / "night" if night else base


def capture_both(model, camera, *, mural=None, shots=None):
    if not fleet.PACKAGE.fullmatch(model):
        raise ValueError("Invalid vehicle package")
    directory = photo_root(False) / model / datetime.now().strftime("%Y%m%d-%H%M%S-%f")
    directory.mkdir(parents=True)
    for night in (False, True):
        capture(model, camera, run_dir=directory, night=night, keep=night, mural=mural, shots=shots)
        # Publish the daytime set immediately, even if the second pass fails.
        fleet.comparison(directory, model)
    print(f"Combined gallery {directory / 'index.html'}", flush=True)
    return directory


def capture(model, camera, *, kind="car", batch_dir=None, run_dir=None, slot=1, keep=True,
            night=False, both=False, mural=None, shots=None):
    client = DevBridgeClient("http://127.0.0.1:" + str(int(os.environ["VISE_DEV_BRIDGE_PORT"])),
                             token=os.environ["VISE_DEV_BRIDGE_TOKEN"], timeout=12)
    script = (HERE / "photo.luau").read_text(encoding="utf-8")
    quiet = "local sweepNow = true\n" + (HERE / "quiet.luau").read_text(encoding="utf-8")
    handle = ""
    clearance = 0
    dimensions = None
    opened = False
    pitch = 0.105 if kind == "aircraft" else 0.045
    runner = fleet.RUNNER if batch_dir else RUNNER
    message = scenery.sign_message(scenery.legend(runner / "mods/stream/vehicles" / model))
    board_id = ""

    def run(action, angle=0, distance=0, height=0, fov=0, wide=False):
        interior = distance == 0 and fov > 0
        shift = center_offset(angle, dimensions) if distance and kind == "car" and not wide else 0
        camera_pitch = 0.29 if interior else .039 if wide else pitch
        args = (f'local action, model, camera = "{action}", vise.mm3_64("{model}"), {camera}\n'
                f'local mural, wide = {str(bool(mural)).lower()}, {str(wide).lower()}\n'
                f'local boardID, message = "{board_id}", {json.dumps(message)}\n'
                f'local night, fleet = {str(night).lower()}, {str(bool(batch_dir)).lower()}\n'
                f'local interior, openDoors = {str(interior).lower()}, {str(opened).lower()}\n'
                f'local lateral = {shift}\n'
                f'local kind, expected, pitch, slot = "{kind}", "{handle}", {camera_pitch}, {slot}\n'
                f'local spawnHeight, clearance = {max(0.8, clearance+0.25)}, {clearance}\n'
                f'local heading, distance, height, fov = math.rad({angle}), {distance}, {height}, {fov}\n')
        result = client.eval(quiet if action == "sweep" else args + script, timeout_ms=5000)
        if not result.get("ok"):
            raise RuntimeError(result.get("error", action))
        return result.get("result")

    def wait(action, *args, timeout=20):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            result = run(action, *args)
            if result:
                return result
            time.sleep(0.15)
        raise TimeoutError(f"Timed out during {action} for {model}")

    def pose_vehicle(pose):
        run("sweep")
        run("pose", *pose)
        time.sleep(0.12)
        run("camera", *pose)
        wait("check", *pose)
        if night and kind != "aircraft":
            time.sleep(0.25)
            run("illuminate")

    def frame():
        for attempt in range(6):
            try:
                raw = client.screenshot(max_width=1920 if batch_dir else 3840).png_bytes
                with Image.open(io.BytesIO(raw)) as im:
                    if abs(im.width / im.height - 16 / 9) > 0.02:
                        raise ValueError("Set the photo runner to 16:9 before capturing.")
                    return ImageOps.fit(im.convert("RGB"), (1920, 960), Image.Resampling.LANCZOS)
            except DevBridgeHttpError as exc:
                if exc.status_code != 503 or attempt == 5:
                    raise
                time.sleep(1)

    print(f"Loading {model}", flush=True)
    if slot == 1 or both:
        run("setup")
        if batch_dir and slot == 1:
            time.sleep(8)  # Let the one-time location banner fade out.
    wait("empty", timeout=4)
    run("request")
    pending = finished = False
    try:
        dimensions = wait("bounds")
        def poses_for(open_doors):
            return {name: ((0, 0, 0, 75) if name == "interior" else
                           (angle, *framing(angle, dimensions, kind, open_doors)))
                    for name, angle in shot_list(kind, open_doors, shots).items()}
        poses = poses_for(False)
        if mural and (shots is None or "mural" in shots):
            # Centre the wall, including both edges in the 2:1 crop.
            poses["mural"] = (VIEWS["quarter"], 11.5, 1.8, 20.5 if mural == "Race" else 24, True)
        clearance = -dimensions[0][2]
        if not 0 < clearance < 5:
            raise ValueError(f"Bad ground offset: {dimensions}")
        print(f"  {kind} bounds {dimensions}", flush=True)
        pending = True
        wait("spawn")
        handle = wait("found")
        if not isinstance(handle, str) or len(handle) != 32 or not all(c in "0123456789abcdef" for c in handle):
            raise BayError("Invalid vehicle reference")
        pending = False
        if kind == "car":
            time.sleep(0.45 if batch_dir else 2)
        wait("settle", timeout=4)
        time.sleep(1.1 if batch_dir else 2)
        wait("freeze")
        run("board-request")
        if not mural:
            wait("wall-spawn", timeout=5)
            wait("wall-ready", timeout=5)
        wait("board-spawn", timeout=5)
        board_id = wait("board-ready", timeout=5)
        if not isinstance(board_id, str) or len(board_id) != 32 or not all(c in "0123456789abcdef" for c in board_id):
            raise BayError("Invalid board reference")
        run("board-write")
        if run_dir:
            dest = run_dir / ("night" if night else "day")
        elif batch_dir:
            dest = batch_dir / model
        else:
            dest = photo_root(night) / model / datetime.now().strftime("%Y%m%d-%H%M%S-%f")
        def save_period(staging):
            nonlocal opened
            gallery = staging / "preview"
            gallery.mkdir(parents=True)
            def photograph(views):
                for name, pose in views.items():
                    view = ("open-" if opened else "") + name
                    print(f"Capturing {view}", flush=True)
                    pose_vehicle(pose)
                    time.sleep(1.2 if name in ("quarter", "interior", "mural") else 0.75)
                    if run("sweep"):
                        time.sleep(0.2)
                    image = select_frame([frame() for _ in range(3)])
                    if not run("check", *pose):
                        raise RuntimeError(f"Camera, vehicle or doors moved during {view}")
                    image.save(gallery / f"{view}.png", compress_level=2)
                    image.resize((640, 320), Image.Resampling.LANCZOS).save(gallery / f"{view}-card.png")

            photograph(poses)
            open_poses = poses_for(True) if night else {}
            if open_poses and run("open"):
                opened = True
                try:
                    wait("doors-ready", timeout=3)
                    photograph(open_poses)
                finally:
                    opened = False
                    run("close")
                    wait("doors-ready", timeout=3)
            elif not poses:
                raise RuntimeError(f"No requested views available for {model} (no working passenger doors).")
            cover = next(iter(poses), None) or "open-" + next(iter(open_poses))
            shutil.copyfile(gallery / f"{cover}-card.png", staging / "preview.png")
            if not batch_dir or both:
                compare.describe(staging, runner / "mods/stream/vehicles", {model: kind}, night, shots=shots)
                fleet.gallery(staging, {model: "saved"}, poses, night=night, single=True)

        # Keep the same vehicle, paint and registration for both lighting passes.
        # Publish each period separately so a night failure leaves the day shots usable.
        periods = ("day", "night") if both else ("night" if night else "day",)
        for period in periods:
            if both:
                print(f"Lighting {period}", flush=True)
            if both and period == "night":
                night = True
                run("setup")
                time.sleep(2)  # Settle the new clock, weather and exposure.
            target = dest / period if both else dest
            target.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
                staging = Path(tmp) / "shots"
                save_period(staging)
                staging.rename(target)
            if both:
                fleet.comparison(dest, model)
        if keep and poses:
            pose_vehicle(next(iter(poses.values())))
        finished = True
        print(f"Saved {dest}", flush=True)
    finally:
        try:
            if pending:
                raise BayError(f"Unconfirmed spawn of {model}")
            if handle and not (finished and keep):
                run("board-remove")
                run("remove")
                time.sleep(0.15)
                if not run("empty"):
                    run("clear")
                wait("empty", timeout=5)
                print("Vehicle deleted" if run("retired") else "Vehicle released outside bay", flush=True)
        except Exception as exc:
            raise BayError(f"Could not verify bay clearance for {model}: {exc}") from exc
        finally:
            run("release")
    return dest


def batch(camera, *, night=False, both=False, before=None, before_label=None, after_label=None, shots=None):
    models = fleet.inventory(fleet.RUNNER / "mods")
    if shots:
        models = {name: kind for name, kind in models.items()
                  if shot_list(kind, False, shots) or shot_list(kind, True, shots)}
        if not models:
            raise ValueError("No installed vehicle supports the selected shots.")
    directory = photo_root(night) / "batches" / datetime.now().strftime("%Y%m%d-%H%M%S-%f")
    directory.mkdir(parents=True)
    compare.describe(directory, fleet.RUNNER / "mods/stream/vehicles", models, night, both=both, shots=shots)
    print(f"Gallery {directory}", flush=True)
    status = dict.fromkeys(models, "pending")

    def save():
        temp = directory / "progress.tmp"
        temp.write_text(json.dumps(status, indent=2), encoding="utf-8")
        temp.replace(directory / "progress.json")
        fleet.gallery(directory, status, () if shots else VIEWS, night=night, both=both)

    fatal = None
    for index, (model, kind) in enumerate(models.items(), 1):
        print(f"[{index}/{len(models)}] {model}", flush=True)
        status[model] = "capturing"
        save()
        try:
            capture(model, camera, batch_dir=directory, kind=kind, slot=index,
                    keep=index == len(models), night=night, both=both, shots=shots)
            status[model] = "saved"
        except Exception as exc:
            status[model] = f"Failed: {exc}"
            print(status[model], flush=True)
            if isinstance(exc, BayError):
                fatal = exc
                break
        finally:
            save()
    count = list(status.values()).count("saved")
    print(f"Saved {count}/{len(models)} vehicles in {directory}")
    if before:
        compare.build(before, directory, directory / "review", before_label=before_label, after_label=after_label)
    if fatal:
        raise fatal
    if count != len(models):
        raise RuntimeError(f"See {directory / 'progress.json'} for missing views.")
    return directory


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("stage", "scenery", "capture"))
    parser.add_argument("model")
    parser.add_argument("arg", help="Installed vehicle folder or game camera handle")
    parser.add_argument("--mural", choices=scenery.MURALS)
    parser.add_argument("--shots", help="Comma-separated camera names or lights, taillights, headlights")
    parser.add_argument("--before", type=Path, help="Saved Bay 01 run to compare with the new captures")
    parser.add_argument("--before-label")
    parser.add_argument("--after-label")
    lighting = parser.add_mutually_exclusive_group()
    lighting.add_argument("--day", action="store_true", help="Day only")
    lighting.add_argument("--night", action="store_true", help="Midnight only")
    lighting.add_argument("--both", action="store_true", help="Day and midnight (default for the fleet)")
    options = parser.parse_args(argv)
    action, model, arg = options.action, options.model, options.arg
    shots = select_shots(parser, options)
    if model.lower() == "all":
        model = "all"
        options.both = not (options.day or options.night)
    labels = dict(before_label=options.before_label, after_label=options.after_label)
    if options.before and action == "stage":
        baseline = compare.check(options.before, model, night=options.night, both=options.both, shots=shots)
        if model == "all":
            installed = fleet.inventory(Path(arg).resolve().parents[1])
            if not baseline.keys() & installed.keys():
                parser.error("The baseline has no installed vehicles in common.")
    if model == "all":
        if (fleet.RUNNER / ".workshop-bay01").read_text().strip() != "Fleet-Bay01-v1":
            raise ValueError("Unrecognized fleet runner.")
        if action == "stage":
            fleet.stage(arg)
        elif action == "scenery":
            refresh_scenery(arg, fleet.RUNNER)
        elif action == "capture":
            batch(int(arg), night=options.night, both=options.both, before=options.before, shots=shots, **labels)
        else:
            raise ValueError(action)
        return
    if not fleet.PACKAGE.fullmatch(model):
        raise ValueError("Use an installed Workshop package name, e.g. bmwm84_gta5.")
    if (RUNNER / ".workshop-bay01").read_text().strip() != "Direct-Bay01-v1":
        raise ValueError("Unrecognized photo runner.")
    if action == "stage":
        stage(model, arg)
    elif action == "scenery":
        refresh_scenery(arg, RUNNER, options.mural)
    elif action == "capture":
        if options.both:
            directory = capture_both(model, int(arg), mural=options.mural, shots=shots)
        else:
            directory = capture(model, int(arg), night=options.night, mural=options.mural, shots=shots)
        if options.before:
            compare.build(options.before, directory, directory / "review", **labels)
    else:
        raise ValueError(action)


if __name__ == "__main__":
    main()
