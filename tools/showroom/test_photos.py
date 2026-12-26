"""Offline checks. Run with python -B tools/showroom/test_photos.py."""
from itertools import permutations
from pathlib import Path
import io
import tempfile
import os
import unittest
from unittest.mock import patch
import json

from PIL import Image

import photos
import scenery


class PhotoTests(unittest.TestCase):
    def test_mural_wall_uses_contiguous_geometry_and_separate_uv_regions(self):
        for mural, keys in scenery.MURALS.items():
            bay = scenery.floor(1)
            n = len(bay.uv)
            scenery.paint_wall(bay, mural)
            self.assertTrue(all(.5 < u < .75 and .5 < v < .75 for u,v in bay.uv[:n]))
            regions = {(int(u*2),int(v*2)) for u,v in bay.uv[n:]}
            self.assertEqual(regions, {(i%2,i//2) for i in range(len(keys))})
            self.assertTrue(all(y > -9.81 for _,y,_ in bay.pos[n:]))
            self.assertTrue(all(y > 0 for _,y,_ in bay.nrm[n:]))
            stride = (len(bay.pos)-n)//len(keys)
            for split in range(n+stride, len(bay.pos), stride):
                self.assertEqual(bay.pos[split-stride+1], bay.pos[split])

    def test_mural_block_order_and_pavement(self):
        import numpy as np
        def panel(byte):
            for i in range(8):
                yield np.full((128 >> i,)*2,byte,dtype="V8")
        surface, _ = scenery.pavement()
        levels = list(scenery.atlas_levels(surface, [panel(b"l"*8),panel(b"r"*8)]))
        self.assertEqual([len(level) for level in levels], [8*(256 >> i)**2 for i in range(9)])
        for i, level in enumerate(levels[:-1]):
            n = 128 >> i
            grid = np.frombuffer(level,dtype="V8").reshape(2*n,2*n)
            self.assertEqual(grid[:n,:n].tobytes(), b"l"*8*n*n)
            self.assertEqual(grid[:n,n:].tobytes(), b"r"*8*n*n)
            if i == 0:
                self.assertEqual(grid[n:n+64,n:n+64].tobytes(), scenery.bc1(surface))

    def test_mural_texture_is_one_resident_allocation(self):
        chart, _ = scenery.pavement()
        donor = bytes.fromhex("ffc03f60410220028edf682000000000")
        pool = {"index_of": {123: 0}, "records": [donor]}
        with tempfile.TemporaryDirectory() as tmp, patch.object(
                scenery.ttpf, "read_pool_directory", return_value=pool):
            path = Path(tmp) / "data/ttdb/weapons/ttdb_weapons.ttpf"
            dest = Path(tmp) / "bay.dgtex"
            scenery.write_map(path, 123, 72, chart, dest, panels=[])
            texture = scenery.dgtex.read_dgtex(dest)
            self.assertEqual(texture["pieces"], [720896])
            self.assertEqual(texture["align"], 65536)
            self.assertEqual(texture["record"][4] & 7, 0)
            info = scenery.ttpf.descriptor_fields(texture["record"])
            self.assertEqual((info["width"], info["height"], info["mips"]), (1024,1024,9))

    def test_board_uses_package_labels(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "road_car_gta5"
            folder.mkdir()
            with patch.dict(os.environ, LOCALAPPDATA=tmp):
                self.assertEqual(scenery.legend(folder), ("UNKNOWN", "ROAD CAR"))
                src = Path(tmp) / "local.rageconv.workshop/imports/road_car"
                src.mkdir(parents=True)
                (src / "vehicles.meta").write_text(
                    "<Items><Item><modelName>other</modelName><gameName>Wrong</gameName></Item>"
                    "<Item><modelName>ROAD_CAR</modelName><gameName>Example</gameName>"
                    "<vehicleMakeName>Make</vehicleMakeName></Item></Items>")
                self.assertEqual(scenery.legend(folder), ("MAKE", "EXAMPLE"))
            path = folder / "rvr-identifier.json"
            path.write_text(json.dumps({"make": "SRT", "model": "ViperTA"}))
            rows = scenery.legend(folder)
            self.assertEqual(rows, ("SRT", "VIPERTA"))
            self.assertEqual(scenery.sign_message(rows).split(), ["SRT", "VIPERTA"])
            path.write_text(json.dumps({"make": "Café", "model": "Ford Mustang Shelby GT500 '20"}))
            rows = scenery.legend(folder)
            self.assertEqual(rows[0], "CAFE")
            self.assertEqual(scenery.sign_message(rows).split(),
                             ["CAFE", "FORD", "MUSTANG", "SHELBY", "GT500", "'20"])

    def test_native_board_text(self):
        message = scenery.sign_message(("FORD", "FORD MUSTANG GT 20"))
        self.assertEqual(message.split(), ["FORD", "MUSTANG", "GT", "20"])
        message = scenery.sign_message(("A"*255, "型~n~\\\"\n"))
        self.assertLess(len(message), 255)
        self.assertTrue(message.isascii())
        self.assertNotIn("~", message)
        self.assertNotIn("\n", message)
        self.assertNotIn('"', message)

    def test_wall_sign_uses_the_bundled_mesh_and_neon_palette(self):
        source = Path(__file__).with_name("assets") / "Workshop.obj"
        sign = scenery.mesh.read_obj(source, scenery.UV)
        self.assertIn(scenery.UV["led"], sign.uv)
        self.assertIn(scenery.UV["steel"], sign.uv)
        lo, hi = sign.bounds()
        self.assertAlmostEqual(hi[0]-lo[0], 3.72, delta=.05)
        self.assertLess(hi[2]-lo[2], .45)

    def test_pavement_has_a_flat_palette_and_grain(self):
        surface, normals = scenery.pavement()
        for texture in (surface, normals):
            self.assertEqual(texture.size, (256,256))
            self.assertEqual([len(scenery.bc1(texture.resize((256 >> i,)*2))) for i in range(7)],
                             [32768,8192,2048,512,128,32,8])
        for name,(u,v) in scenery.UV.items():
            xy = int(u*256),int(v*256)
            self.assertEqual(surface.getpixel(xy), scenery.COLORS[name])
            self.assertEqual(normals.getpixel(xy), (128,128,255))
        road = surface.crop((0,0,256,224)).convert("L")
        self.assertGreater(len(road.getcolors()), 50)
        self.assertLess(road.getextrema()[1], 120)

    def test_tiles_cover_both_bays_without_sampling_paint(self):
        for scale in (1,2.5):
            floor = scenery.floor(scale)
            self.assertEqual(floor.bounds(), ((-10*scale,-10*scale,0), (10*scale,10*scale,0)))
            self.assertTrue(all(0 < u < 1 and 0 < v < .875 for u,v in floor.uv))
            self.assertEqual(len(set(floor.pos)), len(set(zip(floor.pos, floor.uv))))

    def test_cabin_and_rear_views(self):
        standard = photos.shot_list("car")
        self.assertEqual(len(standard), 6)
        self.assertEqual(standard["rear"], -141)
        self.assertEqual(standard["straight-rear"] - standard["front"], 180)
        self.assertIn("interior", standard)
        opened = photos.shot_list("car", True)
        self.assertEqual(len(opened), 9)
        for angle in ("side", "quarter", "rear"):
            self.assertEqual(opened[angle], -opened[angle + "-right"])
        for kind in ("bike", "aircraft"):
            self.assertFalse(photos.shot_list(kind, True))
            self.assertNotIn("interior", photos.shot_list(kind))
        bounds = [[-1.02, -2.51, -0.58], [1.02, 2.34, 0.72]]
        for angle in (0, 180):
            distance, _, fov = photos.framing(angle, bounds, opened=True)
            self.assertLess(distance, 12.5)
            self.assertGreater(fov, 11.42)

    def test_single_car_gallery(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            (directory / "preview").mkdir()
            for name in ("interior", "open-interior", "open-straight-rear", "mural"):
                (directory / "preview" / (name + ".png")).touch()
            photos.fleet.gallery(directory, {"viper_gta5": "saved"}, photos.VIEWS,
                                 night=True, single=True)
            page = (directory / "index.html").read_text(encoding="utf-8")
            self.assertIn('href="preview/open-straight-rear.png"', page)
            self.assertIn('href="preview/interior.png"', page)
            self.assertIn('href="preview/mural.png"', page)
            self.assertNotIn('href="preview/open-mural.png"', page)
            self.assertNotIn('href="preview/open-side.png"', page)
            self.assertNotIn("viper_gta5/preview/", page)

    def test_both_saves_one_portable_run_with_two_galleries(self):
        def evaluate(script, **kwargs):
            action = script.split('"')[1]
            replies = {"bounds": [[-1, -2, -.5], [1, 2, .8]],
                       "found": "a"*32, "board-ready": "b"*32}
            return {"ok": True, "result": replies.get(action, True)}

        frame = io.BytesIO()
        Image.new("RGB", (32,18)).save(frame, "PNG")
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.dict(os.environ, VISE_DEV_BRIDGE_PORT="1234", VISE_DEV_BRIDGE_TOKEN="test"), \
                patch.object(photos, "DevBridgeClient") as bridge, patch.object(photos.time, "sleep"), \
                patch.object(photos.ImageOps, "fit", side_effect=lambda im,*args: im):
            bridge.return_value.eval.side_effect = evaluate
            bridge.return_value.screenshot.return_value.png_bytes = frame.getvalue()
            model = "fmgt_gta5"
            run = photos.capture_both(model, 257, mural="Race")
            self.assertEqual(run.parent, photos.photo_root(False) / model)
            self.assertFalse(photos.photo_root(True).exists())
            self.assertEqual({p.name for p in run.iterdir()}, {"day", "night", "index.html"})
            page = (run / "index.html").read_text(encoding="utf-8")
            self.assertIn("23 photos", page)
            self.assertNotIn("@@", page)
            for period, count in (("day",7), ("night",16)):
                self.assertTrue((run / period / "index.html").is_file())
                self.assertIn(f'href="{period}/index.html"', page)
                self.assertEqual(page.count(f'href="{period}/preview/'), count)
                for image in (run / period / "preview").glob("*.png"):
                    self.assertIn(image.relative_to(run).as_posix(), page)
            self.assertNotIn("day/preview/open-", page)
            self.assertIn('href="night/preview/open-interior.png"', page)
            other = photos.capture_both(model, 257)
            self.assertNotEqual(other, run)
            self.assertNotIn("mural.png", (other / "index.html").read_text(encoding="utf-8"))
            self.assertEqual(page, (run / "index.html").read_text(encoding="utf-8"))

    def test_night_failure_preserves_day_gallery(self):
        def capture(model, camera, *, run_dir, night, keep, mural, shots):
            self.assertEqual(keep, night)
            if night:
                raise RuntimeError("Night pass failed")
            folder = run_dir / "day/preview"
            folder.mkdir(parents=True)
            (folder / "quarter.png").touch()

        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.object(photos, "capture", side_effect=capture):
            with self.assertRaisesRegex(RuntimeError, "Night pass failed"):
                photos.capture_both("fmgt_gta5", 257)
            index, = Path(tmp).rglob("index.html")
            page = index.read_text(encoding="utf-8")
            self.assertIn('href="day/preview/quarter.png"', page)
            self.assertNotIn('href="night/', page)
            self.assertNotIn('href="#doors"', page)

    def test_fleet_defaults_to_both_periods_and_accepts_explicit_overrides(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos.fleet, "RUNNER", Path(tmp)), \
                patch.object(photos, "batch") as batch:
            (Path(tmp) / ".workshop-bay01").write_text("Fleet-Bay01-v1")
            for args, both, night in [([], True, False), (["--both"], True, False),
                                      (["--night"], False, True), (["--day"], False, False)]:
                photos.main(["capture", "all", "257", "--before", "baseline", *args])
                batch.assert_called_once_with(257, both=both, night=night, shots=None, before=Path("baseline"),
                                              before_label=None, after_label=None)
                batch.reset_mock()

    def test_light_shots_capture_and_compare_only_two_midnight_views(self):
        actions = []

        def evaluate(script, **kwargs):
            action = script.split('"')[1]
            actions.append(action)
            if action == "setup":
                self.assertIn("local night, fleet = true, true", script)
            replies = {"bounds": [[-1, -2, -.5], [1, 2, .8]], "found": "a"*32, "board-ready": "b"*32}
            return {"ok": True, "result": replies.get(action, True)}

        frame = io.BytesIO()
        Image.new("RGB", (32, 18)).save(frame, "PNG")
        models = {"a_gta5": "car"}
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.object(photos.fleet, "RUNNER", Path(tmp)), \
                patch.object(photos.fleet, "inventory", return_value=models), \
                patch.dict(os.environ, VISE_DEV_BRIDGE_PORT="1234", VISE_DEV_BRIDGE_TOKEN="test"), \
                patch.object(photos, "DevBridgeClient") as bridge, patch.object(photos.time, "sleep"), \
                patch.object(photos.ImageOps, "fit", side_effect=lambda im,*args: im):
            (Path(tmp) / ".workshop-bay01").write_text("Fleet-Bay01-v1")
            bridge.return_value.eval.side_effect = evaluate
            bridge.return_value.screenshot.return_value.png_bytes = frame.getvalue()
            before = Path(tmp) / "baseline"
            for period in ("night", "day"):
                folder = before / "a_gta5" / period / "preview"
                folder.mkdir(parents=True)
                for name in photos.VIEWS:
                    (folder / f"{name}.png").write_bytes(frame.getvalue())
            (before / "progress.json").write_text(json.dumps({"a_gta5": "saved"}))
            photos.compare.describe(before, Path(tmp), models, False, both=True)
            shots = ("straight-rear", "front")
            photos.compare.check(before, "all", night=True, shots=shots)
            photos.main(["capture", "all", "257", "--shots", "taillights,HEADLIGHTS,front",
                         "--before", str(before)])
            run, = (photos.photo_root(True) / "batches").iterdir()
            self.assertEqual(json.loads((run / "run.json").read_bytes())["shots"], list(shots))
            self.assertEqual(actions.count("setup"), 1)
            self.assertNotIn("open", actions)
            self.assertEqual(bridge.return_value.screenshot.call_count, 6)  # Three frames per view
            self.assertEqual(set(photos.compare.read(run)["a_gta5"]["shots"]), {("night", v) for v in shots})
            self.assertNotIn("quarter.png", (run / "index.html").read_text(encoding="utf-8"))
            for side in ("before", "after"):
                images = (run / "review" / side / "a_gta5").rglob("*.png")
                self.assertEqual({(p.parent.name, p.stem) for p in images if not p.stem.endswith("-card")},
                                 {("night", v) for v in shots})

    def test_shot_lighting_overrides_and_door_selection(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos.fleet, "RUNNER", Path(tmp)), \
                patch.object(photos, "batch") as batch:
            (Path(tmp) / ".workshop-bay01").write_text("Fleet-Bay01-v1")
            for names, flags, night, both in [
                    ("lights", [], True, False), ("taillights", ["--both"], False, True),
                    ("headlights", ["--day"], False, False), ("side,interior", [], False, True),
                    ("open-rear-right", [], True, False)]:
                photos.main(["capture", "all", "257", "--shots", names, *flags])
                args = batch.call_args.kwargs
                self.assertEqual((args["night"], args["both"]), (night, both))
                if names == "lights":
                    self.assertEqual(args["shots"], ("straight-rear", "front"))
            self.assertEqual(photos.shot_list("car", True, args["shots"]), {"rear-right": 141})
            self.assertFalse(photos.shot_list("car", False, args["shots"]))
            self.assertFalse(photos.shot_list("bike", True, args["shots"]))

    def test_invalid_shots_fail_before_staging(self):
        with patch("sys.stderr", new=io.StringIO()), patch.object(photos.fleet, "stage") as stage:
            for args in (["typo"], ["front,"], ["open-front", "--day"], ["open-side", "--both"], ["mural"]):
                with self.subTest(args=args), self.assertRaises(SystemExit):
                    photos.main(["stage", "all", "vehicles", "--shots", *args])
            stage.assert_not_called()

    def test_full_fleet_reuses_vehicle_and_resets_clock_between_models(self):
        events = []

        def evaluate(script, **kwargs):
            action = script.split('"')[1]
            if action in ("setup", "spawn", "illuminate"):
                events.append((action, "local night, fleet = true, true" in script))
            replies = {"bounds": [[-1, -2, -.5], [1, 2, .8]], "found": "a"*32, "board-ready": "b"*32}
            return {"ok": True, "result": replies.get(action, True)}

        frame = io.BytesIO()
        Image.new("RGB", (32, 18)).save(frame, "PNG")
        models = {"a_gta5": "car", "b_gta5": "bike", "c_gta5": "aircraft"}
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.object(photos.fleet, "inventory", return_value=models), \
                patch.dict(os.environ, VISE_DEV_BRIDGE_PORT="1234", VISE_DEV_BRIDGE_TOKEN="test"), \
                patch.object(photos, "DevBridgeClient") as bridge, patch.object(photos.time, "sleep"), \
                patch.object(photos.ImageOps, "fit", side_effect=lambda im,*args: im):
            bridge.return_value.eval.side_effect = evaluate
            bridge.return_value.screenshot.return_value.png_bytes = frame.getvalue()
            directory = photos.batch(257, both=True)
            self.assertEqual([e for e in events if e[0] != "illuminate"],
                             [("setup", False), ("spawn", False), ("setup", True)] * 3)
            self.assertEqual([e for e in events if e[0] == "illuminate"], [("illuminate", True)] * 20)
            page = (directory / "index.html").read_text(encoding="utf-8")
            self.assertIn('href="a_gta5/index.html"', page)
            self.assertIn('href="a_gta5/night/preview/open-front.png"', page)
            self.assertNotIn('day/preview/open-', page)
            self.assertIn('href="b_gta5/day/preview/side.png"', page)
            self.assertNotIn("c_gta5/night/preview/interior", page)
            data = photos.compare.check(directory, "all", both=True)
            self.assertEqual([len(c["shots"]) for c in data.values()], [21, 10, 10])
            for car in models:
                self.assertTrue((directory / car / "index.html").is_file())

    def test_night_batch_keeps_day_gallery_separate(self):
        models = {"a_gta5": "car", "b_gta5": "bike", "c_gta5": "aircraft"}
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.object(photos.fleet, "inventory", return_value=models), \
                patch.object(photos, "capture") as capture:
            for night in (False, True):
                capture.reset_mock()
                photos.batch(257, night=night)
                calls = capture.call_args_list
                self.assertEqual([c.kwargs["kind"] for c in calls], list(models.values()))
                self.assertTrue(all(c.kwargs["night"] == night for c in calls))
                folder = calls[0].kwargs["batch_dir"]
                base = Path(tmp) / "work/showroom-photos"
                self.assertEqual(folder.parent, (base / "night" if night else base) / "batches")
                page = (folder / "index.html").read_text(encoding="utf-8")
                self.assertEqual("Midnight" in page, night)
                self.assertNotIn("@@", page)
            self.assertEqual(len(list(Path(tmp).rglob("index.html"))), 2)

    def test_motorcycle_camera_is_consistent(self):
        bounds = [[-0.41, -1.10, -0.54], [0.37, 1.05, 1.26]]
        positions = set()
        for angle in photos.VIEWS.values():
            distance, height, fov = photos.framing(angle, bounds, "bike")
            self.assertGreater(fov, 11.42)
            positions.add((distance, height))
        self.assertEqual(len(positions), 1)

    def test_short_tall_car_keeps_the_room_visible(self):
        bounds = [[-.811, -1.82, -.204], [.801, 1.69, 1.626]]
        front = photos.framing(0, bounds)
        for angle in photos.VIEWS.values():
            self.assertEqual(photos.framing(angle, bounds), front)

    def test_asymmetric_vehicle_and_aircraft(self):
        bounds = [[-1, -3.02, -0.68], [1, 2.42, 0.7]]
        self.assertAlmostEqual(photos.center_offset(-90, bounds), -0.3)
        for angle in photos.VIEWS.values():
            d, z, fov = photos.framing(angle, [[-6.8, -9.6, -1.3], [6.8, 6.8, 3]], "aircraft")
            self.assertTrue(10 < d < 27 and 0 < z < 6.6 and 11.42 < fov < 90)

    def test_batch_progress_and_cleanup_failure(self):
        models = {"first_gta5": "car", "next_gta5": "bike", "last_gta5": "car"}
        with tempfile.TemporaryDirectory() as tmp, patch.object(photos, "ROOT", Path(tmp)), \
                patch.object(photos.fleet, "inventory", return_value=models), \
                patch.object(photos, "capture", side_effect=[ValueError("<model>"), None,
                                                             photos.BayError("occupied")]) as capture:
            with self.assertRaises(photos.BayError):
                photos.batch(257)
            self.assertEqual([c.args[0] for c in capture.call_args_list], list(models))
            self.assertEqual([c.kwargs["keep"] for c in capture.call_args_list], [False, False, True])
            report, = Path(tmp).rglob("progress.json")
            self.assertEqual(json.loads(report.read_text())["next_gta5"], "saved")
            page = report.with_name("index.html").read_text(encoding="utf-8")
            self.assertIn("&lt;model&gt;", page)
            self.assertIn("next_gta5/preview/quarter.png", page)

    def test_camera_inside_room(self):
        for w, length, h in [(1.6, 3.1, 1.4), (2.2, 5.32, 1.46), (2.6, 6.8, 2.6)]:
            for angle in photos.VIEWS.values():
                distance, height, fov = photos.framing(angle, [[0, 0, 0], [w, length, h]])
                self.assertGreater(distance, length / 2)
                self.assertLess(distance - 3, 9.8)
                self.assertTrue(0 < height < 6.6)
                self.assertTrue(0 < fov < 90)

    def test_invalid_bounds(self):
        for size in [[0, 0, 0], [3, 10, 2], [float("nan"), 3, 2]]:
            with self.assertRaises(ValueError):
                photos.framing(-39, [[0, 0, 0], size])

    def test_frame_with_no_moving_debris_wins(self):
        clean = Image.new("L", (32, 32), 128)
        first, second = clean.copy(), clean.copy()
        first.paste(255, (0, 0, 3, 4))
        second.paste(0, (15, 19, 20, 22))
        for frames in permutations([clean, first, second]):
            self.assertIs(photos.select_frame(frames), clean)


if __name__ == "__main__":
    unittest.main()
