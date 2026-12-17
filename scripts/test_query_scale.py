import unittest

from query_scale import collect, verify, LAYOUTS


class Scale(unittest.TestCase):
    def test_validates_native_quantiles_and_each_layout(self):
        line = ("gpu_trace=[1.0,2.0,3.0]\n"
                "Standard fps=450 gpu=2 p95=3 p99=3 mem=50 hits=1 hash=abc\n")
        text = line + line.replace("Standard", "Partitioned")
        self.assertEqual(collect(text, LAYOUTS.values(), 3)["Standard"]["maximum"], 3)
        for bad in (line, line + line, text.replace("p99=3", "p99=2"),
                    text.replace("mem=50", "mem=NaN"), text + "gpu_trace=[1]"):
            with self.assertRaises(ValueError):
                collect(bad, LAYOUTS.values(), 3)

    def test_separate_motion_and_material_lines_stay_with_their_layout(self):
        def report(name, speed):
            return (f"gpu_trace=[1]\nvelocity={speed} position=0.0000001\nmaterial_hash=abc\n"
                    f"{name} fps=10 gpu=1 p95=1 p99=1 mem=100 hits=4 hash=a error=0 tris=10\n")
        text = report("Standard", "0.0004") + report("Partitioned", "0.0003")
        rows = collect(text, LAYOUTS.values(), 1)
        self.assertEqual(rows["Standard"]["material_hash"], "abc")
        self.assertEqual(rows["Partitioned"]["velocity"], "0.0003")
        with self.assertRaises(ValueError):
            collect(text.replace("0.0004", "0.004"), LAYOUTS.values(), 1)

    def test_matching_incomplete_reports_are_rejected(self):
        for name, base, fields in (
            ("flight4k", dict(trees=10, actor=2, hash="a", error=0., velocity=0.), ("error", "velocity")),
            ("moving", dict(hits=1, tris=1, hash="a", error=0.), ("tris", "error")),
        ):
            rows = {f"{api}/{name}/{layout}": base
                    for api in ("dx12", "vulkan") for layout in LAYOUTS.values()}
            verify(rows, [name])
            for key in fields:
                value = base.pop(key)
                with self.assertRaises(ValueError):
                    verify(rows, [name])
                base[key] = value

    def test_hit_drift_is_a_failure(self):
        rows = {f"{api}/flight/{layout}": dict(trees=10, actor=2, hash="a", velocity=0., error=0.)
                for api in ("dx12", "vulkan") for layout in LAYOUTS.values()}
        verify(rows, ["flight"])
        rows["vulkan/flight/Standard"]["actor"] = 1
        with self.assertRaises(ValueError):
            verify(rows, ["flight"])
