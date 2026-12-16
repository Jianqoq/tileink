"""Intervals and resource IDs have different scopes in the native trace."""
import unittest

from query_profile import rows


def duration(ns):
    seconds, nanos = divmod(ns, 1_000_000_000)
    return {"secs": seconds, "nanos": nanos}


class ProfileTests(unittest.TestCase):
    def test_sync_is_separate_and_bandwidth_uses_logical_copy_extent(self):
        step = dict(name="copy_texture", layout=None, grid=None, indirect=False,
                    elapsed=duration(2000), synchronization=duration(1500),
                    barriers=1, logical_bytes=1024, resources=[
                        dict(index=0, read=True, write=False, bytes=4096, kind="texture"),
                        dict(index=1, read=False, write=True, bytes=4096, kind="texture"),
                    ])
        submission = dict(elapsed=duration(4200), completion_wait=duration(1_100_000_000),
                          passes=[step, dict(step, elapsed=duration(0))])
        first, second = rows([[6, "sampling", submission]])
        self.assertEqual(first["gpu_us"], 2)
        self.assertEqual(first["sync_us"], 1.5)
        self.assertEqual(first["logical_GB_s"], .512)
        self.assertEqual(first["resources"], "0:texture:R:4096 1:texture:W:4096")
        self.assertEqual(first["submission_wait_us"], 1_100_000)
        self.assertIsNone(second["logical_GB_s"])
        self.assertEqual(second["index"], 1)
        self.assertEqual(list(rows([])), [])
