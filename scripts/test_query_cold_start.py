"""Cold-start measurements count every frame, including first construction."""
import json
from pathlib import Path
import tempfile
import unittest

from query_cold_start import summarize, distribution, read_run, compare


class ColdStartTests(unittest.TestCase):
    def test_shader_binary_and_telemetry_identify_the_measured_workload(self):
        from query_cold_start import shader_digest, check_telemetry
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            shader = path / "sample.shader"
            for api, signature in (("dx12", b"DXBC"), ("vulkan", bytes.fromhex("03022307"))):
                shader.write_bytes(b"TILEINKSHADER-01" + bytes(72) + signature)
                self.assertEqual(len(shader_digest(shader, api)), 64)
                with self.assertRaisesRegex(ValueError, "backend"):
                    shader_digest(shader, "vulkan" if api == "dx12" else "dx12")
            csv = path / "device.csv"
            csv.write_text("2026/01/01 00:00:00.000, 123, 400, P5, 0, 0, 100, 1.0\\n")
            with self.assertRaisesRegex(ValueError, "telemetry"):
                check_telemetry(csv, 1000, 1200)
    def test_exit_sample_cannot_cover_a_gap_inside_the_process(self):
        from datetime import datetime
        from query_cold_start import check_telemetry
        start = datetime(2026, 1, 1).timestamp() * 1000
        with tempfile.TemporaryDirectory() as directory:
            csv = Path(directory) / "device.csv"
            csv.write_text("".join(
                f"2026/01/01 00:00:{stamp}, 123, 400, P5, 0, 0, 100, 1.0\n"
                for stamp in ("00.100", "02.050")))
            with self.assertRaisesRegex(ValueError, "telemetry"):
                check_telemetry(csv, start, start + 2000)
            check_telemetry(csv, start, start + 600)


    def test_nearest_rank_and_strict_limit(self):
        result = distribution(range(1, 101), 95)
        self.assertEqual([result[k] for k in ("median", "p95", "p99", "max")], [50, 95, 99, 100])
        self.assertEqual(result["slow"], 5)
        self.assertEqual(result["slow_pct"], 5)

    def test_slow_starts_and_slow_frames_have_different_denominators(self):
        trials = [[7, 15, 17] + [2] * 24, [8] + [2] * 26]
        result = summarize(trials, 10)
        self.assertEqual(result["first_frame"]["slow"], 0)
        self.assertEqual(result["worst_per_start"]["slow_pct"], 50)
        self.assertEqual(result["all_frames"]["slow"], 2)
        self.assertEqual(result["all_frames"]["n"], 54)
        self.assertEqual(result["startup_window"]["n"], 48)
        self.assertEqual(result["steady"]["slow"], 0)

    def test_late_spike_counts_even_outside_startup(self):
        result = summarize([[8] + [2] * 23 + [11]], 10)
        self.assertEqual(result["startup_window"]["slow"], 0)
        self.assertEqual(result["worst_per_start"]["slow"], 1)
        self.assertEqual(result["steady"]["slow"], 1)

    def test_reject_corrupt_or_negative_samples(self):
        for group in ([], [0], [-1], [float("inf")], [float("nan")]):
            with self.assertRaises(ValueError):
                distribution(group, 10)

    def test_compare_rejects_changed_workload_results_and_bytecode(self):
        section = {"shaders": ["kernel"], "pipeline_count": 1}
        manifest = {"count": 100, "idle": 6, "fields": "clock"}
        before = dict(manifest=manifest, output=("hash",), dx12=section, vulkan=section)
        compare(before, before)
        for changed in (dict(manifest=dict(manifest, idle=5)),
                        dict(manifest=dict(manifest, gpu="different GPU")), dict(output=("changed",)),
                        dict(dx12=dict(section, shaders=["changed"])),
                        dict(vulkan=dict(section, pipeline_count=2))):
            with self.assertRaises(ValueError):
                compare(before, dict(before, **changed))

    def test_incomplete_or_missing_cache_run_is_invalid(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            (path / "trace.log").write_text("frame=0 pose=0.1 query=3.0")
            (path / "run.json").write_text(json.dumps(
                dict(idle_s=6, shader_files=1, pipeline_files=1, wall_ms=1)))
            with self.assertRaisesRegex(ValueError, "cache"):
                read_run(path, 6)
            for kind in ("shaders", "pipelines"):
                (path / kind).mkdir()
                (path / kind / "key.shader").write_bytes(b"payload")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                read_run(path, 6)


if __name__ == "__main__":
    unittest.main()
