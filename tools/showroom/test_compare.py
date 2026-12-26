"""Offline regression checks for before/after matching, publishing and failure handling."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import compare
import photos


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.before = self.root / "old run"
        self.after = self.root / "new run"
        self.output = self.after / "review"
        self.a = "one_gta5"
        self.b = "two_gta5"

    def preview(self, directory, names):
        preview = directory / "preview"
        preview.mkdir(parents=True)
        for name in names:
            (preview / f"{name}.png").write_bytes(f"{directory.name} {name}".encode())
            (preview / f"{name}-card.png").write_bytes(b"thumbnail")

    def batch(self, directory, shots, night=False):
        for model, views in shots.items():
            self.preview(directory / model, views)
        (directory / "progress.json").write_text(json.dumps(dict.fromkeys(shots, "saved")))
        compare.describe(directory, self.root, dict.fromkeys(shots, "car"), night)

    def test_batch_matches_by_model_and_view_and_keeps_missing_sides(self):
        self.batch(self.before, {self.a: ["quarter", "rear", "front"], self.b: ["side"]})
        self.batch(self.after, {"new_gta5": ["front"], self.a: ["front", "rear", "side"]})
        (self.before / self.a / "preview/front-card.png").unlink()
        data = compare.build(self.before, self.after, self.output, before_label="Master", after_label="PR #40")
        self.assertEqual((data["matched"], data["missing"]), (2, 4))
        cars = {c["name"]: c for c in data["vehicles"]}
        self.assertEqual(cars[self.b]["issues"], ["After · Vehicle absent"])
        self.assertEqual(cars["new_gta5"]["issues"], ["Before · Vehicle absent"])
        shots = {s["view"]: s for s in cars[self.a]["shots"]}
        self.assertIsNone(shots["quarter"]["after"])
        self.assertIsNone(shots["side"]["before"])
        self.assertEqual(shots["front"]["before"][0], shots["front"]["before"][1])
        self.assertEqual(shots["front"]["after"][1], f"after/{self.a}/day/front-card.png")
        self.assertEqual((self.output / shots["front"]["before"][0]).read_bytes(), b"one_gta5 front")
        self.assertFalse((self.before / "review").exists())
        self.assertEqual(compare.read(self.after).keys(), {self.a, "new_gta5"})
        with self.assertRaises(FileExistsError):
            compare.build(self.before, self.after, self.output)

    def test_single_car_selection_keeps_missing_requested_view_from_fleet(self):
        self.batch(self.before, {self.a: ["quarter", "front", "straight-rear"], self.b: ["front"]}, night=True)
        requested = ("straight-rear", "front")
        compare.check(self.before, self.a, night=True, shots=requested)
        with self.assertRaisesRegex(ValueError, "none of the requested"):
            compare.check(self.before, self.b, night=True, shots=("straight-rear",))
        self.preview(self.after, ["front"])
        compare.describe(self.after, self.root, {self.a: "car"}, True, shots=requested)
        data = compare.build(self.before, self.after, self.output)
        self.assertEqual((data["matched"], data["missing"]), (1, 1))
        car, = data["vehicles"]
        self.assertEqual(car["name"], self.a)
        shots = {s["view"]: s for s in car["shots"]}
        self.assertEqual(set(shots), set(requested))
        self.assertIsNone(shots["straight-rear"]["after"])

    def test_lighting_doors_and_mural_stay_separate(self):
        for run in (self.before, self.after):
            for period in ("day", "night"):
                target = run / period
                self.preview(target, ["front", "mural"] + (["open-front"] if period == "night" else []))
                compare.describe(target, self.root, {self.a: "car"}, period == "night")
            (run / "index.html").touch()
        compare.check(self.before / "index.html", self.a, both=True)
        with self.assertRaisesRegex(ValueError, "lighting"):
            compare.check(self.before, self.a)
        with self.assertRaisesRegex(ValueError, "baseline"):
            compare.check(self.before, self.b, both=True)
        data = compare.build(self.before, self.after, self.output)
        shots = data["vehicles"][0]["shots"]
        self.assertEqual([(s["period"], s["view"]) for s in shots],
                         [("night", "front"), ("night", "mural"), ("night", "open-front"),
                          ("day", "front"), ("day", "mural")])
        self.assertEqual(len({s["id"] for s in shots}), 5)
        for s in shots:
            for key in ("before", "after"):
                self.assertEqual((self.output / s[key][0]).read_text(), f"{s['period']} {s['view']}")

    def test_full_batch_pairs_each_period_and_preserves_partial_day(self):
        for batch in (self.before, self.after):
            self.preview(batch / self.a / "day", ["front"])
            self.preview(batch / self.a / "night", ["front", "open-front"])
            self.preview(batch / self.b / "day", ["front"])
            status = {self.a: "saved", self.b: "Failed: night"}
            if batch == self.before:
                self.preview(batch / self.b / "night", ["front"])
                status[self.b] = "saved"
            (batch / "progress.json").write_text(json.dumps(status))
            compare.describe(batch, self.root, dict.fromkeys(status, "car"), False, both=True)
        compare.check(self.before, "all", both=True)
        with self.assertRaisesRegex(ValueError, "lighting"):
            compare.check(self.before, "all", night=True)
        data = compare.build(self.before, self.after, self.output)
        self.assertEqual((data["matched"], data["missing"]), (4, 1))
        first, second = data["vehicles"]
        self.assertEqual(second["issues"], ["After · night · Failed: night"])
        self.assertEqual([s["id"] for s in first["shots"]], [
            f"{self.a}/night/front.png", f"{self.a}/night/open-front.png", f"{self.a}/day/front.png"])
        for shot in first["shots"]:
            for key in ("before", "after"):
                self.assertEqual((self.output / shot[key][0]).read_text(), f"{shot['period']} {shot['view']}")

    def test_legacy_batch_and_single_and_no_cross_lighting_pairs(self):
        self.batch(self.before, {self.a: ["side"]})
        (self.before / "run.json").unlink()
        compare.check(self.before, "all")
        old = self.root / self.a / "timestamp"
        self.preview(old, ["side"])
        (old / "index.html").write_text("<title>Bay 01 · Midnight · Low beams</title>", encoding="utf-8")
        compare.check(old, self.a, night=True)
        data = compare.build(self.before, old, self.output)
        self.assertEqual((data["matched"], data["missing"]), (0, 2))

    def test_gallery_works_without_scripts(self):
        self.batch(self.before, {self.a: ["quarter", "front", "side"]})
        self.batch(self.after, {self.a: ["front", "quarter"]})
        compare.build(self.before, self.after, self.output, before_label="A & B")
        filename = f"vehicle-{self.a}.html"
        for name in ("index.html", "browse.html"):
            html = (self.output / name).read_text(encoding="utf-8").split("<script")[0]
            self.assertIn(f'href="{filename}"', html)
            self.assertIn(f'src="after/{self.a}/day/quarter-card.png"', html)
            self.assertIn("A &amp; B", html)
        detail = (self.output / filename).read_text(encoding="utf-8")
        self.assertNotIn("<script", detail)
        self.assertIn('href="browse.html"', detail)
        self.assertIn("Missing after shot", detail)
        for side in ("before", "after"):
            self.assertIn(f'href="{side}/{self.a}/day/front.png"', detail)
            self.assertIn(f'src="{side}/{self.a}/day/front-card.png"', detail)

    def test_bad_baselines_and_escaping(self):
        self.batch(self.before, {self.a: ["front"]})
        self.batch(self.after, {self.b: ["front"]})
        with self.assertRaisesRegex(ValueError, "common"):
            compare.build(self.before, self.after, self.output)
        with self.assertRaisesRegex(ValueError, "different"):
            compare.build(self.before, self.before, self.output)
        attack = "</script><img src=x>"
        (self.after / "progress.json").write_text(json.dumps({self.a: attack}))
        (self.after / "run.json").unlink()
        compare.build(self.before, self.after, self.output, after_label=attack)
        page = (self.output / "index.html").read_text(encoding="utf-8")
        self.assertNotIn(attack, page)
        self.assertNotIn("@@DATA@@", page)
        (self.before / "progress.json").write_text(json.dumps({"../one_gta5": "saved"}))
        with self.assertRaisesRegex(ValueError, "vehicle list"):
            compare.check(self.before, "all")

    def test_batch_publishes_partial_review_when_cleanup_stops_run(self):
        self.batch(self.before, {self.a: ["front"], self.b: ["front"]})

        def capture(model, camera, *, batch_dir, **kwargs):
            if model == self.b:
                raise photos.BayError("occupied")
            self.preview(batch_dir / model, ["front"])

        with patch.object(photos, "ROOT", self.root), \
                patch.object(photos.fleet, "inventory", return_value={self.a: "car", self.b: "bike"}), \
                patch.object(photos, "capture", side_effect=capture):
            with self.assertRaisesRegex(photos.BayError, "occupied"):
                photos.batch(257, before=self.before)
        review, = self.root.glob("work/showroom-photos/batches/*/review/index.html")
        self.assertIn("Failed: occupied", review.read_text(encoding="utf-8"))
        self.assertTrue(review.parent.parent.joinpath("index.html").exists())


if __name__ == "__main__":
    unittest.main()
