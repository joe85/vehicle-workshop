"""Snapshot Workshop's active vehicles and shared registration for a single boot."""
import hashlib
from html import escape
import json
from pathlib import Path
import re
import shutil
import tempfile

PROFILE = Path(__file__).resolve().parents[2] / "work/photo-fleet"
RUNNER = PROFILE / "runner"
REPORT = Path("stream/rvr_generated/rvr-generated.txt")
PACKAGE = re.compile(r"[A-Za-z0-9_-]{1,128}_gta5")
# Only these private trees belong to this snapshot. Keep the direct map,
# settings, scripts and other mounted changesets separate.
TREES = ("stream/vehicles", "stream/rvr_generated", "platform/data", "platform/anim/rig_sets/rig_sets.zmt", "audio",
         "story000/changesets/ccs_story000_audio_rpf.meta")


def inventory(mods):
    data = json.loads((mods / REPORT).read_bytes())
    models = sorted(data["templates"], key=str.casefold)
    if not models or not all(PACKAGE.fullmatch(name) for name in models):
        raise ValueError("Missing or invalid Workshop model list.")
    vehicles = mods / "stream/vehicles"
    if set(models) != {p.parent.name for p in vehicles.glob("*/rvr-package.ini")}:
        raise ValueError("Installed packages and the Workshop vehicle registry disagree.")
    kinds = {}
    for model in models:
        ini = (vehicles / model / "rvr-package.ini").read_text(encoding="utf-8")
        vehicle_class = re.search(r"^class\s*=\s*(\w+)", ini, re.M)[1]
        kinds[model] = {"flyers": "aircraft", "motorbikes": "bike"}.get(vehicle_class, "car")
    return kinds


def stage(installed):
    src = Path(installed).resolve().parents[1]
    dst = RUNNER / "mods"
    if dst.resolve() != dst or dst.is_relative_to(src) or src.is_relative_to(dst):
        raise ValueError("Expected separate private runner and Workshop mods directories.")
    models = inventory(src)
    report = (src / REPORT).read_bytes()
    data = json.loads(report)
    print(f"Staging {len(models)} active vehicles", flush=True)
    with tempfile.TemporaryDirectory(dir=PROFILE) as temp:
        snapshot = Path(temp) / "snapshot"

        def copy(relative, digest=None):
            target = snapshot / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src / relative, target)
            if digest and hashlib.sha256(target.read_bytes()).hexdigest() != digest:
                raise ValueError(f"Inconsistent Workshop registration: {relative}")

        copy(REPORT)
        copy(REPORT.parent / "lights_and_vehicleinfo.zmt", data["sha256"])
        for kind in ("entry", "layout"):
            digest = data.get(f"{kind}_stream_sha256")
            if digest:
                path, = (src / REPORT.parent).glob(f"vw_{kind}_*.zmt")
                copy(path.relative_to(src), digest)
        if "windows" in data:
            copy("platform/anim/rig_sets/rig_sets.zmt", data["windows"]["sets"])
            copy(REPORT.parent / "addon/vw_window@custom.zrd", data["windows"]["rigs"])
        if data.get("vtol"):
            copy("platform/data/vehiclehandling.zmt", data["vtol"]["sha256"])
        config = "platform/data/gameconfig.zmt"
        if (src / config).is_file():
            copy(config)
        elif len(models) > 23:
            raise ValueError("This fleet exceeds the stock 23-vehicle limit and has no installed gameconfig.")
        for name, digest in (data.get("native_engine_files") or {}).items():
            if name == "ccs_story000_audio_rpf.meta":
                copy(TREES[-1], digest)
            elif re.fullmatch(r"vw_engine_[0-9a-f]+\.rpf", name):
                copy("audio/sfx/" + name, digest)
            elif re.fullmatch(r"\w+\.dat\d+\.rel", name):
                copy("audio/config/" + name, digest)
            else:
                raise ValueError(f"Unexpected Workshop audio file {name}")
        for name in models:
            rel = Path("stream/vehicles") / name
            shutil.copytree(src / rel, snapshot / rel)
        if (src / REPORT).read_bytes() != report or inventory(snapshot) != models:
            raise ValueError("The Workshop installation changed during staging. Try again.")
        for i, tree in enumerate(TREES):
            target = dst / tree
            if target.resolve() != target:
                raise ValueError(f"Unexpected link in photo profile: {target}")
            target.parent.mkdir(parents=True, exist_ok=True)
            if target.exists():
                target.rename(Path(temp) / f"previous-{i}")
            if (snapshot / tree).exists():
                (snapshot / tree).rename(target)


VIEW_LABELS = {
    "quarter": "Front three-quarter", "side": "Side", "rear": "Rear three-quarter",
    "front": "Front", "straight-rear": "Straight rear", "interior": "Driver’s view",
    "mural": "Wide mural", "quarter-right": "Front three-quarter right",
    "side-right": "Right side", "rear-right": "Rear three-quarter right",
}


def comparison(directory, model):
    """Build a portable two-pass gallery from the views actually saved."""
    if not PACKAGE.fullmatch(model):
        raise ValueError("Invalid gallery path")
    counts = {"day": 0, "night": 0}

    def card(period, name, label):
        base = f"{period}/preview/{name}"
        full, thumb = f"{base}.png", f"{base}-card.png"
        if not (directory / full).is_file():
            return ""
        if not (directory / thumb).is_file():
            thumb = full
        counts[period] += 1
        lighting = "Day" if period == "day" else "Night"
        title = f"{lighting} · {label}"
        if name.startswith("open-"):
            title += " · Doors open"
        return (f'<a class="photo {period}" href="{full}" data-view="{name}" aria-label="{title}">'
                f'<img src="{thumb}" alt="{title}" width="640" height="320">'
                f'<span>{lighting}</span></a>')

    pairs, opened = [], []
    for name, label in VIEW_LABELS.items():
        photos = "".join(card(period, name, label) for period in counts)
        if photos:
            pairs.append(f'<section><h2>{label}</h2><div class="pair">{photos}</div></section>')
        photo = card("night", "open-" + name, label)
        if photo:
            opened.append(f'<section><h3>{label}</h3>{photo}</section>')

    links = []
    for period, count in counts.items():
        if count and (directory / period / "index.html").is_file():
            links.append(f'<a href="{period}/index.html">{period.title()} gallery · {count} ↗</a>')
    if opened:
        links.append(f'<a href="#doors">Doors open ↓</a>')
        pairs.append('<section id="doors"><h2>Passenger doors open</h2><div class="grid">'
                     + "".join(opened) + '</div></section>')
    page = Path(__file__).with_name("comparison.html").read_text(encoding="utf-8")
    page = page.replace("@@MODEL@@", model).replace("@@COUNT@@", str(sum(counts.values())))
    page = page.replace("@@LINKS@@", "".join(links)).replace("@@PHOTOS@@", "\n".join(pairs))
    temp = directory / "index.tmp"
    temp.write_text(page, encoding="utf-8")
    temp.replace(directory / "index.html")


def gallery(directory, status, views, *, night=False, single=False, both=False):
    """Build a local contact sheet. All paths are relative so runs can move."""
    cards = []
    options = {}
    for model, state in status.items():
        if not PACKAGE.fullmatch(model):
            raise ValueError("Invalid gallery path")
        images = []
        periods = ("night", "day") if both else ("",)
        if state != "saved":
            images.append(f'<p>{escape(state)}</p>')
            if not both:
                periods = ()
        title = model
        if both and (directory / model / "index.html").is_file():
            title = f'<a href="{model}/index.html">{model} · Day and night ↗</a>'
        for period in periods:
            folder = "preview" if single else f"{model}/preview"
            if period:
                folder = f"{model}/{period}/preview"
                if not (directory / folder).is_dir():
                    continue
            for prefix in ("", "open-"):
                if period == "day" and prefix:
                    continue
                group = []
                for name, label in VIEW_LABELS.items():
                    view = prefix + name
                    base = f"{folder}/{view}"
                    if (both or prefix or name not in views) and not (directory / f"{base}.png").is_file():
                        continue
                    caption = ("Doors open · " if prefix else "") + label
                    options[view] = caption
                    group.append(f'<a href="{base}.png" data-view="{view}" '
                                 f'aria-label="{model} {period} {caption}"><img loading="lazy" '
                                 f'src="{base}-card.png" alt="{caption}"><span>{label}</span></a>')
                if group:
                    text = " · ".join(filter(None, [period.title(), "Passenger doors open" if prefix else ""]))
                    heading = f'<h3>{text}</h3>' if text else ''
                    images.append(f'<section>{heading}<div>{"".join(group)}</div></section>')
        cards.append(f'<article><h2>{title}</h2>{"".join(images)}</article>')
    page = Path(__file__).with_name("gallery.html").read_text(encoding="utf-8")
    page = page.replace("@@TITLE@@", "Day and night" if both else "Midnight · Low beams" if night else "Vehicle review")
    page = page.replace("@@OPTIONS@@", "".join(
        f'<option value="{key}">{value}</option>' for key,value in options.items()))
    page = page.replace("@@TOTAL@@", str(len(status))).replace(
        "@@SAVED@@", str(list(status.values()).count("saved")))
    temp = directory / "index.tmp"
    temp.write_text(page.replace("@@GALLERY@@", "\n".join(cards)), encoding="utf-8")
    temp.replace(directory / "index.html")
