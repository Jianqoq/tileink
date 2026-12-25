"""Small CPU checks for the scorekeeper, independent of the SDK."""
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import numpy as np

import cases
import metrics


class QualityTests(unittest.TestCase):
    def test_protected_regions_cover_every_pose_and_budget(self):
        self.assertEqual(cases.POSES.keys(), cases.REGIONS.keys())
        self.assertEqual(cases.SAMPLES, (1, 4))
        for name in cases.POSES:
            self.assertEqual(max(cases.POSES[name]), 30)
            self.assertTrue(cases.REGIONS[name])
            self.assertNotIn("full", cases.REGIONS[name])
            self.assertEqual(list(cases.POSES[name]), sorted(cases.POSES[name]))
            for x, y, x1, y1 in cases.REGIONS[name].values():
                self.assertTrue(0 <= x < x1-1 < cases.SIZE[0] and 0 <= y < y1-1 < cases.SIZE[1])

    def test_references_match_every_distinct_pose(self):
        folder = Path(__file__).parent / "reference"
        manifest = json.loads((folder / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["overrides"], cases.REFERENCE_OVERRIDES)
        self.assertEqual(manifest["overrides"]["automotive"]["samples"], 8192)
        images = manifest["images"]
        expected = {cases.ref_name(name, frame)
                    for name, poses in cases.POSES.items() for frame in poses}
        self.assertEqual(images.keys(), expected)
        installed = {cases.ref_name(name, frame)
                     for name in cases.select_cases() for frame in cases.POSES[name]}
        self.assertEqual({p.name for p in folder.glob("*.exr")}, installed)
        for name in installed:
            self.assertEqual(hashlib.sha256((folder / name).read_bytes()).hexdigest(), images[name])
        for name, poses in cases.POSES.items():
            for frame in poses:
                if frame != min(poses):
                    self.assertIn(cases.pose_id(name, frame-1), poses.values())

    def test_relight_requires_both_states_and_scores_each_transition(self):
        self.assertEqual([cases.pose_id("relight", i) for i in (10, 11, 22, 23)],
                         [24, 11, 11, 24])
        self.assertIn("relight", cases.LIGHT_CASES)
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            ref = folder / "reference"
            ref.mkdir()
            (ref / "relight-11.exr").touch()
            with self.assertRaisesRegex(FileNotFoundError, "relight-24"):
                cases.select_cases(folder=folder)
            (ref / "relight-24.exr").touch()
            self.assertEqual(cases.select_cases(["relight"], folder=folder), ["relight"])

    def test_sign_requires_local_reference_except_during_baking(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            self.assertNotIn("sign", cases.select_cases(folder=folder))
            self.assertEqual(cases.select_cases(["sign"], folder=folder, baking=True), ["sign"])
            with self.assertRaises(FileNotFoundError):
                cases.select_cases(["sign"], folder=folder)
            (folder / "reference").mkdir()
            (folder / "reference" / cases.ref_name("sign", 24)).touch()
            self.assertIn("sign", cases.select_cases(folder=folder))

    def test_local_automotive_requires_both_files_when_selected(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            self.assertEqual(cases.select_cases(folder=folder), [n for n in cases.POSES if n not in ("automotive", *cases.LOCAL_CASES)])
            with self.assertRaises(FileNotFoundError):
                cases.select_cases(["automotive"], folder=folder)
            scene = folder / "automotive.blend"
            scene.touch()
            self.assertIn("automotive", cases.select_cases(folder=folder, baking=True))
            with self.assertRaises(FileNotFoundError):
                cases.select_cases(folder=folder)
            (folder / "reference").mkdir()
            (folder / "reference" / cases.ref_name("automotive", 24)).touch()
            self.assertIn("automotive", cases.select_cases(folder=folder))
            scene.unlink()
            with self.assertRaises(FileNotFoundError):
                cases.select_cases(folder=folder)
            self.assertEqual(cases.select_cases(["studio"], folder=folder), ["studio"])

    def test_frozen_limits_cover_all_backends_and_survive_subset_updates(self):
        path = Path(__file__).parent / "best.csv"
        limits = metrics.read(path)
        metrics.check_table(limits, metrics.expected_keys(cases.POSES, cases.BACKENDS))
        selection = metrics.expected_keys(["grove"], ["dx12"])
        updated, issues = metrics.compare({k: (0., *limits[k][1:]) for k in selection}, limits)
        self.assertFalse(issues)
        for key, values in limits.items():
            expected = (0., *values[1:]) if key in selection else values
            self.assertEqual(updated[key], expected)

    def test_blurred_lines_and_wrong_motion_fail_at_equal_mean(self):
        truth = np.zeros((12, 16, 3), np.float32)
        truth[:, ::2] = 1
        blur = np.full_like(truth, .5)
        regions = {"rails": (0, 0, 16, 12)}
        exact, prior = metrics.measure(truth, truth, regions, None)
        self.assertEqual(exact["rails"], (0., 0., 0., None))
        blurred, _ = metrics.measure(blur, truth, regions, prior)
        self.assertGreater(blurred["rails"][1], .4)
        self.assertGreater(blurred["rails"][2], .4)
        self.assertGreater(blurred["rails"][3], .4)
        moved = truth[:, ::-1]
        right, _ = metrics.measure(moved, moved, regions, prior)
        stuck, _ = metrics.measure(truth, moved, regions, prior)
        self.assertEqual(right["rails"][-1], 0.)
        self.assertEqual(stuck["rails"][-1], 1.)

    def test_nonfinite_mismatched_and_empty_images_fail_closed(self):
        ref = np.zeros((8, 8, 3), np.float32)
        roi = {"a": (0, 0, 4, 4)}
        for image in [ref[:-1], ref[:, :, :2], ref+np.nan, ref+np.inf]:
            with self.assertRaises(ValueError):
                metrics.measure(image, ref, roi, None)
        with self.assertRaises(ValueError):
            metrics.measure(ref, ref, {"empty": (5, 0, 5, 3)}, None)

    def test_single_local_regression_cannot_be_averaged_or_written_away(self):
        a = ("dx12", 1, "grove", 24, "layers")
        b = ("vulkan", 4, "grove", 24, "full")
        old = {a: (.05, .07, .12, .05), b: (.10, .2, .3, .1)}
        new = {a: (.02, .071, .10, .03), b: (.03, .1, .2, .08)}
        best, issues = metrics.compare(new, old)
        self.assertEqual(issues, [(*a, "gradient_mae", .071, .07)])
        self.assertEqual(best[a], (.02, .07, .10, .03))
        for invalid in [{b: new[b]}, {**old, a: (0., 1., np.nan, 0.)},
                        {**old, a: (0., 1., 0., None)}, {**old, a: (-1., 0., 0., 0.)}]:
            with self.assertRaises(ValueError):
                metrics.check_table(invalid, set(old))
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "best.csv"
            metrics.write(path, old)
            with self.assertRaises(ValueError):
                metrics.tighten(path, old, new)
            self.assertEqual(metrics.read(path), old)
            metrics.tighten(path, old, best)
            self.assertEqual(metrics.read(path), best)
            with self.assertRaises(RuntimeError):
                metrics.tighten(path, old, best)
            with path.open("a", encoding="utf-8") as f:
                f.write("dx12,1,grove,24,layers,0,0,0,0\n")
            with self.assertRaises(ValueError):
                metrics.read(path)
