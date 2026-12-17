import sqlite3
import unittest

import query_nsight as qc


class Counters(unittest.TestCase):
    def test_replay_identity_and_budget(self):
        log = ("extent=2560x1440 mixed=true sparse=false pressure=false "
               "estimates=0123456789abcdef selected=48 draws=3800000\n")
        self.assertEqual(qc.replay(log, "1440p", "mixed")["selected"], 48)
        fixed = "policy fixed=true transforms=false periodic=false\n" + log
        with self.assertRaises(ValueError):
            qc.replay(fixed, "1440p", "mixed")
        with self.assertRaises(ValueError):
            qc.replay(fixed, "1440p", "mixed", fixed=True)
        self.assertEqual(qc.replay(fixed.replace("3800000", "7372800"), "1440p",
                                   "mixed", fixed=True)["draws"], 7372800)
        for size, case in [("1080p", "mixed"), ("4k", "mixed"), ("1440p", "sparse")]:
            with self.assertRaises(ValueError):
                qc.replay(log, size, case)
        for bad in ["", log + log, log.replace("3800000", "1"), log.replace("48", "9999999"),
                    log.replace("abcdef", "abcdeZ"), log.replace("pressure=false", "pressure=true")]:
            with self.assertRaises(ValueError):
                qc.replay(bad, "1440p", "mixed")

    def test_replay_does_not_confuse_visibility_with_estimator_identity(self):
        row = dict(trees=1, actor=1, hash="1234", estimates="5678", draws=5, selected=1)
        self.assertEqual(qc.mismatches(row, dict(row, estimates="90ab"), True), ["estimates"])
        self.assertEqual(qc.mismatches(row, dict(row, hash="abcd"), False), ["hash"])
        self.assertFalse(qc.mismatches(row, dict(row, draws=6), False))

    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE TARGET_INFO_SESSION_START_TIME(utcEpochNs);
            INSERT INTO TARGET_INFO_SESSION_START_TIME VALUES(9000000);
            CREATE TABLE TARGET_INFO_GPU_METRICS(typeId,metricId,metricName);
            CREATE TABLE GPU_METRICS(timestamp,typeId,metricId,value);
        """)
        for i, name in enumerate(qc.CACHE, 42):
            self.db.execute("INSERT INTO TARGET_INFO_GPU_METRICS VALUES(7,?,?)", (i, name))
        for t, value in [(0, 10), (1000000, 60), (2000000, 70), (3000000, 15)]:
            for i in range(42, 46):
                self.db.execute("INSERT INTO GPU_METRICS VALUES(?,7,?,?)", (t, i, 100 if i == 42 and t == 2000000 else value))

    def test_exact_time_range_and_metric_names(self):
        result = qc.systems(self.db, 10, 12)
        self.assertEqual(result["l1"], 65)
        self.assertEqual(result["l2"], 65)
        self.assertEqual(result["samples"], 2)
        self.assertEqual(result["busy_l1"], 70)

    def test_reject_truncation_and_multiple_gpus(self):
        with self.assertRaises(ValueError):
            qc.systems(self.db, 10, 14)
        self.db.execute("INSERT INTO TARGET_INFO_GPU_METRICS SELECT 8,metricId,metricName FROM TARGET_INFO_GPU_METRICS")
        with self.assertRaises(ValueError):
            qc.systems(self.db, 10, 12)

    def test_bad_gpu_trace(self):
        with self.assertRaises(ValueError):
            qc.graphics(["smsp__inst_executed.sum\t123"])
        fields = [f"{name}\t10" for name in qc.STALLS]
        self.assertEqual(qc.graphics(fields)["long_l1tex"], 10)
        for bad in ["NaN", "101", "-0.1"]:
            with self.assertRaises(ValueError):
                qc.graphics([f"{name}\t{bad}" for name in qc.STALLS])

    def test_thresholds_use_points_and_keep_correctness(self):
        baseline = dict(fps=300, gpu=1, p95=2, p99=3, mem=900, hash="1",
                        trees=20, actor=40, error=0, velocity=0, busy_l1=80, busy_l2=80, busy_issue=25,
                        long_l1tex=20, long_rt=5, short=1)
        self.assertFalse(qc.regressions(baseline, baseline, 0.05, 2, 4))
        changed = dict(baseline, fps=280, p99=3.2, busy_l1=77, long_l1tex=23, mem=910, hash="2")
        self.assertEqual(set(qc.regressions(changed, baseline, 0.05, 2, 4)),
                         {"fps", "p99", "busy_l1", "long_l1tex", "mem", "hash"})
