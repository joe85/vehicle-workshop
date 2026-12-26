"""Compare two saved Bay 01 runs without changing either set of captures."""
import argparse
from html import escape
import json
from pathlib import Path
import shutil
import tempfile
from uuid import uuid4

import fleet


def describe(directory, vehicles, models, night, *, both=False, shots=None):
    """Keep identifiers and lighting with the run even if its folder is renamed."""
    details = {}
    for name, kind in models.items():
        path = vehicles / name / "rvr-identifier.json"
        info = json.loads(path.read_bytes()) if path.is_file() else {}
        title = " ".join(str(info.get(field) or "").strip() for field in ("make", "model")).strip()
        details[name] = {"type": kind, "title": title}
    data = {"lighting": "both" if both else "night" if night else "day", "models": details}
    if shots:
        data["shots"] = list(shots)
    (directory / "run.json").write_text(json.dumps(data, indent=2), encoding="utf-8")


def folder(path):
    path = Path(path).resolve(strict=True)
    return path.parent if path.name == "index.html" and path.is_file() else path


def overview(root):
    """Read only known capture layouts. Never scan sub-galleries or previous comparisons."""
    meta = root / "run.json"
    info = {}
    progress = root / "progress.json"
    if progress.is_file():
        status = json.loads(progress.read_bytes())
    elif (root / "preview").is_dir():
        if meta.is_file():
            model, = json.loads(meta.read_bytes())["models"]
        else:
            parent = root.parent.parent if root.name in ("day", "night") else root.parent
            model = parent.name
        status = {model: "saved"}
    else:
        raise ValueError(f"Expected a Bay 01 run folder or its index.html: {root}")
    if not status or not all(fleet.PACKAGE.fullmatch(n) for n in status):
        raise ValueError(f"Invalid vehicle list in {root}")
    if meta.is_file():
        info = json.loads(meta.read_bytes())
        lighting = info["lighting"]
        models = info["models"]
        if lighting not in ("day", "night", "both") or set(models) != set(status):
            raise ValueError(f"Invalid run metadata in {root}")
    else:
        # Old single and batch galleries predate run.json.
        index = root / "index.html"
        midnight = index.is_file() and "Midnight · Low beams" in index.read_text(encoding="utf-8")
        lighting = "night" if midnight or root.name == "night" or root.parent.parent.name == "night" else "day"
        models = {}
    return status, models, lighting, progress.is_file(), info.get("shots")


def read(path):
    root = folder(path)
    parts = [root / t for t in ("day", "night") if (root / t / "preview").is_dir()] or [root]
    vehicles = {}
    for part in parts:
        status, models, period, batch, selection = overview(part)
        for name, state in status.items():
            details = models.get(name, {})
            car = vehicles.setdefault(name, {"title": details.get("title"), "type": details.get("type"),
                                             "status": {}, "shots": {}, "selection": selection})
            base = part / name if batch else part
            for lighting in (("night", "day") if period == "both" else (period,)):
                preview = (base / lighting if period == "both" else base) / "preview"
                car["status"][lighting] = "saved" if period == "both" and preview.is_dir() else state
                for image in preview.glob("*.png"):
                    if image.stem.endswith("-card") or not image.is_file():
                        continue
                    view = image.stem
                    if view.removeprefix("open-") not in fleet.VIEW_LABELS:
                        raise ValueError(f"Unknown shot: {image}")
                    car["shots"][lighting, view] = image
    return vehicles


def check(before, model, *, night=False, both=False, shots=None):
    vehicles = read(before)
    if shots and model != "all" and model in vehicles:
        vehicles = {model: vehicles[model]}
    if model != "all" and set(vehicles) != {model}:
        raise ValueError(f"Choose a baseline for {model}")
    expected = {"day", "night"} if both else {"night" if night else "day"}
    periods = {t for car in vehicles.values() for t in car["status"]}
    if not expected <= periods or (not shots and periods != expected):
        raise ValueError(f"Baseline lighting is {', '.join(sorted(periods))}. Match -Day, -Night or -Both to that run.")
    if not any(car["shots"] for car in vehicles.values()):
        raise ValueError("The baseline contains no photos.")
    if shots:
        vehicles = {n: c for n, c in vehicles.items()
                    if any(t in expected and v in shots for t, v in c["shots"])}
        if not vehicles:
            raise ValueError("The baseline has none of the requested shots in this lighting.")
    return vehicles


def copy_shot(src, directory, path):
    if not src:
        return None
    target = directory / path
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, target)
    thumb = src.with_name(src.stem + "-card.png")
    if thumb.is_file():
        card = target.with_name(target.stem + "-card.png")
        shutil.copyfile(thumb, card)
        return [path, card.relative_to(directory).as_posix()]
    return [path, path]


def basic_pair(shot):
    label = " · ".join(filter(None, [shot["period"].title(),
                                     "Doors open" if shot["view"].startswith("open-") else "",
                                     shot["label"]]))
    parts = [f'<article><div class="row"><h2>{escape(label)}</h2></div><div class="pair">']
    for side in ("before", "after"):
        if not shot[side]:
            parts.append(f'<div class="absent">Missing {side} shot</div>')
            continue
        full, thumb = map(escape, shot[side])
        parts.append(f'<figure><a href="{full}"><img src="{thumb}" alt="{side} · {escape(label)}">'
                     f'<span class="label {side}">{side}</span></a></figure>')
    return "".join(parts) + "</div></article>"


def write_pages(directory, data):
    """Keep the fleet and every shot navigable even when a viewer blocks scripts."""
    template = Path(__file__).with_name("review.html").read_text(encoding="utf-8")
    header, fleet_page = template.split("<!-- fleet -->")
    overview, interactive = fleet_page.split("<!-- interactive -->")
    end = "</main></html>"
    versions = '<div class="row runs">' + "".join(
        f'<div><span class="label {side}">{side.title()}</span> <code>{escape(data[side])}</code></div>'
        for side in ("before", "after")) + "</div>"
    cards = []
    for car in data["vehicles"]:
        name, title = car["name"], escape(car["title"])
        shots = car["shots"]
        pairs = sum(bool(s["before"] and s["after"]) for s in shots)
        warning = '<small class="warn">Incomplete</small>' if car["issues"] or pairs != len(shots) else ""
        cover = ""
        if shots:
            hero = next((s for s in shots if s["view"] == "quarter"), shots[0])
            side = "after" if hero["after"] else "before"
            cover = (f'<img loading="lazy" src="{escape(hero[side][1])}" alt="{title}">'
                     f'<span class="label {side}">{side}</span>')
        filename = f"vehicle-{name}.html"
        cards.append(f'<a class="vehicle" href="{filename}"><div class="cover">{cover}</div>'
                     f'<div class="info"><h2>{title}</h2><code>{name}</code><div class="row">'
                     f'<small class="grow">{pairs} {"pair" if pairs == 1 else "pairs"}</small>{warning}</div></div></a>')
        detail = (f'<nav><a id="back" href="browse.html">← Fleet overview</a></nav>'
                  f'<h1>{title}</h1><code>{name}</code>{versions}')
        issues = "".join(f'<p class="warn">{escape(issue)}</p>' for issue in car["issues"])
        photos = "".join(map(basic_pair, shots))
        (directory / filename).write_text(header + detail + issues + photos + end, encoding="utf-8")

    count = f'{len(cards)} vehicles · {data["matched"]} pairs'
    overview = overview.replace("@@COUNT@@", count).replace("@@CARDS@@", "".join(cards))
    page = header + overview.replace("@@VERSIONS@@", versions)
    (directory / "browse.html").write_text(page + end, encoding="utf-8")
    script = interactive.replace("@@DATA@@", json.dumps(data).replace("<", r"\u003c"))
    (directory / "index.html").write_text(page + script, encoding="utf-8")


def build(before, after, output, *, before_label=None, after_label=None):
    """Publish one self-contained review. Missing angles and failed models stay visible."""
    before, after = folder(before), folder(after)
    if before.samefile(after):
        raise ValueError("Choose two different runs.")
    old, new = read(before), read(after)
    # A focused run can reuse a larger baseline. Retain requested baseline
    # images even if the new capture failed, but omit deliberately skipped views.
    if any(c["selection"] for c in new.values()):
        old = {name: car for name, car in old.items() if name in new}
        for name, car in old.items():
            scope = new[name]
            car["status"] = {t: state for t, state in car["status"].items() if t in scope["status"]}
            car["shots"] = {(t, v): path for (t, v), path in car["shots"].items()
                            if t in scope["status"] and v in scope["selection"]}
    if not (old.keys() & new.keys()):
        raise ValueError("These runs have no vehicles in common.")
    output = Path(output).resolve()
    if output.exists():
        raise FileExistsError(f"Choose a new review folder: {output}")
    if output.is_relative_to(before):
        raise ValueError("Keep the review outside the baseline.")
    output.parent.mkdir(parents=True, exist_ok=True)
    vehicles = []
    matched = missing = 0
    views = list(fleet.VIEW_LABELS)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        staging = Path(tmp) / "review"
        staging.mkdir()
        for name in sorted(old.keys() | new.keys(), key=str.casefold):
            left, right = old.get(name, {}), new.get(name, {})
            a, b = left.get("shots", {}), right.get("shots", {})
            car = {"name": name, "title": right.get("title") or left.get("title") or name.removesuffix("_gta5"),
                   "type": right.get("type") or left.get("type") or "unknown", "issues": [], "shots": []}
            for label, side in [("Before", left), ("After", right)]:
                if not side:
                    car["issues"].append(f"{label} · Vehicle absent")
                for period, state in side.get("status", {}).items():
                    if state != "saved":
                        car["issues"].append(f"{label} · {period} · {state}")
                    elif not any(t == period for t, _ in side["shots"]):
                        car["issues"].append(f"{label} · {period} · No photos")
            def order(key):
                period, view = key
                return period != "night", view.startswith("open-"), views.index(view.removeprefix("open-"))
            for key in sorted(a.keys() | b.keys(), key=order):
                period, view = key
                rel = f"{name}/{period}/{view}.png"
                shot = {"id": rel, "period": period, "view": view,
                        "label": fleet.VIEW_LABELS[view.removeprefix("open-")],
                        "before": copy_shot(a.get(key), staging, "before/" + rel),
                        "after": copy_shot(b.get(key), staging, "after/" + rel)}
                car["shots"].append(shot)
                if key in a and key in b:
                    matched += 1
                else:
                    missing += 1
            vehicles.append(car)
        data = {"id": uuid4().hex, "before": before_label or before.name, "after": after_label or after.name,
                "vehicles": vehicles, "matched": matched, "missing": missing}
        write_pages(staging, data)
        staging.rename(output)
    print(f"Before / after · {matched} pairs · {missing} unpaired · {len(vehicles)} vehicles", flush=True)
    print(f"Review {output / 'index.html'}", flush=True)
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--before-label")
    parser.add_argument("--after-label")
    args = parser.parse_args()
    build(args.before, args.after, args.output, before_label=args.before_label, after_label=args.after_label)
