import unittest
from copy import deepcopy

from query_regression import BACKENDS, CASES, check, parse


def log():
    return ("gpu_trace=[1.0,2.0,3.0,7.0]\n"
            "gpu=2 p95=7 p99=7 max_ms=7 samples=4 fps=450 mem=100 start_mib=91 end_mib=93 "
            "error=0 velocity=0.0001 max_xy=0.0001 hash=abc material_hash=fff "
            "actor=1 trees=20 hits=100")


class Regression(unittest.TestCase):
    def test_isolated_spike_is_visible_even_if_p99_is_stable(self):
        trace = [1] * 200
        trace[72] = 35
        data = (log().replace("[1.0,2.0,3.0,7.0]", str(trace))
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


if __name__ == "__main__":
    unittest.main()
