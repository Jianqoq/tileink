import unittest
from copy import deepcopy

from query_regression import BACKENDS, CASES, check, flight_startup, parse


def log(count=4, frames=True):
    prefix = "".join(f"frame={i} pose=0.1 query=0.9 update=Refit layout=Standard\n"
                     for i in range(count + 6)) if frames else ""
    return prefix + ("gpu_trace=[1.0,2.0,3.0,7.0]\n"
            "gpu=2 p95=7 p99=7 max_ms=7 samples=4 fps=450 mem=100 start_mib=91 end_mib=93 "
            "error=0 velocity=0.0001 position=0.0000001 hash=abc material_hash=fff "
            "actor=1 trees=20 hits=100")


class Regression(unittest.TestCase):
    def test_tail_records_update_kind_and_omits_only_warmup(self):
        data = log(101).replace("frame=4 pose=0.1", "frame=4 pose=98.1")
        data = data.replace("frame=6 pose=0.1", "frame=6 pose=6.1")
        data = data.replace("frame=97 pose=0.1 query=0.9 update=Refit",
                            "frame=97 pose=4.1 query=0.9 update=Rebuild")
        row = flight_startup(data, 101)
        self.assertEqual(row["tail_frames"], [6, 97])
        self.assertEqual(row["tail_rebuilds"], 1)
        self.assertEqual(row["refit"]["count"], 100)
        self.assertEqual(row["rebuild"]["maximum"], 5)

    def test_profiled_partitioned_scene_cannot_silently_use_ordinary_tlas(self):
        row = parse("flight", log().replace("Standard", "Partitioned"), 4, flight_mode="ptlas")
        self.assertEqual(row["startup_layout"], "Partitioned")
        with self.assertRaises(ValueError):
            parse("flight", log(), 4, flight_mode="ptlas")

    def test_flight_requires_the_requested_layout_from_the_first_frame(self):
        for mode in ("Partitioned", "Auto"):
            with self.subTest(mode=mode), self.assertRaisesRegex(ValueError, "expected Standard"):
                parse("flight", log().replace("Standard", mode), 4)

    def test_flight_rejects_a_layout_change_even_after_startup(self):
        data = log(30).replace("frame=29 pose=0.1 query=0.9 update=Refit layout=Standard",
                               "frame=29 pose=0.1 query=0.9 update=Rebuild layout=Partitioned")
        with self.assertRaisesRegex(ValueError, "layout changed at frame 29"):
            flight_startup(data, 30)

    def test_startup_gap_includes_host_work_after_first_submission(self):
        trace = "".join(
            f"frame={i} pose=0.1 query=0.9 update=Refit layout=Standard elapsed_us={n}\n"
            for i, n in enumerate([5, 420005, 425005, 430005, 435005, 440005, 445005, 450005, 455005, 460005]))
        row = flight_startup(trace, 4)
        self.assertEqual(row["first_gap_ms"], 420)
        rows = {f"{api}/{case}": parse(case, log(), 4) for api in BACKENDS for case in CASES}
        for api in BACKENDS:
            rows[f"{api}/flight"].update(row)
        self.assertEqual(len(check(rows, None, 0.15, 8, max_first_gap_ms=100)), 2)
        self.assertFalse(check(rows, None, 0.15, 8, max_first_gap_ms=420))
        with self.assertRaisesRegex(ValueError, "startup clock"):
            flight_startup(trace.replace("420005", "1"), 4)

    def test_startup_gate_includes_untimed_frames(self):
        startup = "".join(
            f"frame={i} pose=0.25 query={34.75 if i == 1 else 1} "
            f"update={'Rebuild' if i in (0, 5) else 'Refit'} layout=Standard\n"
            for i in range(10))
        rows = {f"{api}/{case}": parse(case, log(), 4) for api in BACKENDS for case in CASES}
        row = parse("flight", startup + log(frames=False), 4)
        self.assertEqual((row["startup_frame"], row["startup_ms"], row["startup_rebuilds"]), (1, 35, 2))
        self.assertEqual(row["p99"], 7)
        rows["dx12/flight"] = row
        self.assertEqual(check(rows, None, 0.15, 8, 10),
                         ["dx12/flight: warmup frame 1 (Refit Standard) took 35.000 ms"])

    def test_isolated_spike_is_visible_even_if_p99_is_stable(self):
        trace = [1] * 200
        trace[72] = 35
        data = (log(200).replace("[1.0,2.0,3.0,7.0]", str(trace))
                .replace("gpu=2 p95=7 p99=7 max_ms=7 samples=4",
                         "gpu=1 p95=1 p99=1 max_ms=35 samples=200"))
        rows = {f"{api}/{case}": parse(case, data, 200) for api in BACKENDS for case in CASES}
        self.assertEqual(check(rows, None, 0.15, 8, 35), [])
        self.assertIn("dx12/flight: timed sample 73 took 35.000 ms",
                      check(rows, None, 0.15, 8, 10))

    def test_failed_sample_does_not_hide_other_backend(self):
        rows = {f"{api}/{case}": parse(case, log(), 4) for api in BACKENDS for case in CASES}
        del rows["dx12/world"]
        rows["vulkan/reuse"]["error"] = 0.054
        self.assertEqual(check(rows, None, 0.15, 8),
                         ["dx12/world: missing result", "vulkan/reuse: numerical error"])

    def test_reject_position_error_even_with_zero_velocity(self):
        rows = {f"{api}/{case}": parse(case, log(), 4) for api in BACKENDS for case in CASES}
        rows["vulkan/world"] = parse("world", log() + " velocity=0 position=0.2", 4)
        self.assertEqual(check(rows, None, 0.15, 8), ["vulkan/world: numerical error"])

    def test_reject_incomplete_or_invalid_samples(self):
        for field in ("samples=5", "error=nan", "mem=0", "p99=3", "hits=0"):
            with self.subTest(field=field), self.assertRaises(ValueError):
                parse("world", log() + " " + field, 4)

    def test_detect_tail_growth_and_numerical_regression(self):
        old = {f"{api}/{case}": parse(case, log(), 4) for api in BACKENDS for case in CASES}
        new = deepcopy(old)
        new["dx12/budget"]["hash"] = "def"
        self.assertEqual(check(new, old, 0.15, 8), [])
        new["dx12/flight"].update(p99=9, velocity=0.2)
        new["vulkan/local"].update(end_mib=100, material_hash="dead")
        new["vulkan/reuse"].update(mem=110, fps=300)
        errors = check(new, old, 0.15, 8)
        for word in ("p99", "numerical", "grew", "backend mismatch", "world mismatch",
                     "peak memory", "FPS"):
            self.assertTrue(any(word in error for error in errors), word)


class MeasurementEnvironment(unittest.TestCase):
    def test_no_profiles_or_inherited_manifests(self):
        import os
        from unittest.mock import patch
        from query_regression import measurement_environment
        with patch.dict(os.environ, {"TILEINK_QUERY_PROFILE": "a.json",
                                     "TILEINK_QUERY_ALLOCATIONS": "b.json",
                                     "TILEINK_QUERY_PIPELINE_MANIFEST": "c",
                                     "TILEINK_QUERY_ON_DEMAND": "1",
                                     "TILEINK_TEST_VALIDATION": "1",
                                     "TILEINK_NATIVE_GPU": "selected"}, clear=True):
            self.assertEqual(measurement_environment(18),
                             dict(TILEINK_NATIVE_GPU="selected", TILEINK_QUERY_CYCLES="18",
                                  TILEINK_QUERY_TRACE="1"))


if __name__ == "__main__":
    unittest.main()
