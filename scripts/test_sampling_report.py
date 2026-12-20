import tempfile
import unittest
from pathlib import Path

from sampling_runs import merge
from sampling_report import compare, load, rows


class SamplingReportTests(unittest.TestCase):
    HEADER = "sequence,mode,spp,fps,gpu_ms_p50,gpu_ms_p95,texture_bytes,table_bytes\n"
    ROW = "Pcg,fixed,4,100,1.5,2,16384,0\n"

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "performance.csv"

    def test_case_keys_are_typed_and_duplicate_measurements_fail(self):
        self.path.write_text(self.HEADER + self.ROW)
        self.assertEqual(rows(self.path, False)["Pcg", "fixed", 4]["gpu_ms_p50"], 1.5)
        self.path.write_text(self.HEADER + self.ROW * 2)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            rows(self.path, False)

    def test_repeats_keep_all_measurements_and_reject_quality_drift(self):
        def result(fps, error):
            return {"case": "DI", "fps": str(fps), "rmse": str(error)}
        trials = [result(80, 0.1), result(100, 0.1), result(900, 0.1)]
        self.assertEqual(float(merge(trials)["fps"]), 100)
        for changes in ({"rmse": "0.101"}, {"case": "GI"}, {"fps": ""}):
            with self.assertRaises(ValueError):
                merge([*trials, {**trials[-1], **changes}])

    def test_inverted_percentile_and_invalid_timing(self):
        for p50 in ("2.5", "nan", "inf", "-1", "", "0"):
            self.path.write_text(self.HEADER + self.ROW.replace("1.5", p50))
            with self.assertRaises(ValueError):
                rows(self.path, False)

    def test_missing_runs_are_not_reported_as_zero_error(self):
        self.path.write_text(self.HEADER + self.ROW)
        (self.path.parent / "quality.csv").write_text("sequence,mode,spp,signal\n")
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            load(self.path.parent)

    def test_baseline_checks_speed_memory_and_error_by_backend(self):
        old = {"fps": 250, "gpu_ms_p50": 2., "gpu_ms_p95": 3., "bias": -0.1,
               "hdr.rmse": 0.5, "texture_bytes": 300, "heap_observed_bytes": 999}
        def check(**changes):
            return list(compare({"case": {**old, **changes}}, {"case": old}, 0.25, 0.001))
        self.assertFalse(check(fps=210, gpu_ms_p50=2.3, bias=0.02, heap_observed_bytes=9999))
        for key, value in (("fps", 190), ("gpu_ms_p50", 2.6), ("gpu_ms_p95", 4),
                           ("bias", -0.102), ("hdr.rmse", 0.6), ("texture_bytes", 301)):
            self.assertIn(key, check(**{key: value})[0])
        with self.assertRaisesRegex(ValueError, "matrix"):
            list(compare({}, {"missing": old}, 0.25, 0.001))


if __name__ == "__main__":
    unittest.main()
