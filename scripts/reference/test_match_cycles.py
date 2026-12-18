"""Regression checks for the independent error gates and timed confirmation."""
import tempfile
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import match_cycles as bench


class MatchCycles(unittest.TestCase):
    def test_two_limits_and_nonmonotone_sequence(self):
        target = dict(rmse=0.1, mae=0.05)
        rows = [
            dict(spp=8, rmse=0.09, mae=0.055),
            dict(spp=16, rmse=0.11, mae=0.04),
            dict(spp=32, rmse=0.1, mae=0.05),
            dict(spp=64, rmse=0.12, mae=0.07),
            dict(spp=80, rmse=0.08, mae=0.03),
            dict(spp=96, rmse=float('nan'), mae=0.02),
        ]
        self.assertEqual(bench.candidates(rows[::-1], target), [32, 80])
        self.assertEqual(bench.candidates(rows[:2], target), [])

    def test_detail_keeps_both_the_old_result_and_cycles_tail(self):
        old = dict(rmse=.08, mae=.04, p99=.25)
        target = dict(rmse=.09, mae=.039, p99=.22)
        self.assertEqual(bench.detail_limits(target, old), dict(rmse=.08, mae=.039, p99=.22))
        with self.assertRaises(ValueError):
            bench.detail_limits(target, dict(old, p99=float('nan')))

    def test_detail_only_remeasures_failed_pairs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(library=root, targets=root/'targets.csv', curve=root/'curve.csv',
                                   after=root, frames=3, detail_reference=None, detail_from=root/'prior.csv', output=root/'detail.csv')
            common = dict(scene='a', height=1080, rmse=.1, mae=.05, p99=.3)
            bench.write(args.targets, [dict(common, spp=64)])
            bench.write(args.detail_from, [
                dict(common, api=a, build=b, cycles_spp=64, frames=3, passed=1, spp=64,
                     p99=.31 if (a, b) == ('dx12', 'after') else .3)
                for a in ('dx12', 'vulkan') for b in ('before', 'after')])
            bench.write(args.curve, [dict(common, api='dx12', build='after', spp=80)])
            with (patch.object(bench, 'measure', return_value=[dict(rmse=.1, mae=.05, p99=.3, spp=80, frames=3)]) as measure,
                  patch.object(bench, 'SCENES', ['a']), patch.object(bench, 'HEIGHTS', [1080]),
                  patch('builtins.print')):
                bench.check_detail(args)
            measure.assert_called_once_with(root/'dx12.exe', root/'a-1080', [80], 3)
            self.assertEqual([(r['spp'], r['passed']) for r in bench.read(args.output)],
                             [('64', '0'), ('80', '1'), ('64', '1')])

    def test_frozen_gate_rechecks_both_builds_against_the_same_three_limits(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(library=root, targets=root/'targets.csv', curve=root/'curve.csv',
                                   before=root/'before', after=root/'after', frames=3,
                                   detail_reference=root/'history.csv', detail_from=root/'pair.csv',
                                   output=root/'result.csv')
            common = dict(scene='a', height=1080, spp=64, rmse=.1, mae=.05, p99=.3)
            bench.write(args.targets, [common])
            old = [dict(common, api=api, build='before', frames=3, passed=1, cycles_spp=64, p99=.25)
                   for api in ('dx12', 'vulkan')]
            bench.write(args.detail_reference, old)
            pair = [dict(r, build=b, p99=.28 if b == 'before' else .24,
                         mae=.051 if b == 'after' else .05) for r in old for b in ('before', 'after')]
            bench.write(args.detail_from, pair)
            bench.write(args.curve, [dict(r, p99=.25, mae=.05, spp=80) for r in pair])
            with (patch.object(bench, 'measure', return_value=[dict(rmse=.1, mae=.05, p99=.25, spp=80, frames=3)]) as measure,
                  patch.object(bench, 'SCENES', ['a']), patch.object(bench, 'HEIGHTS', [1080]),
                  patch('builtins.print')):
                bench.check_detail(args)
            self.assertEqual([call.args[0] for call in measure.call_args_list],
                             [root/b/f'{api}.exe' for api in ('dx12', 'vulkan') for b in ('before', 'after')])
            self.assertEqual([(r['spp'], r['passed']) for r in bench.read(args.output)],
                             [('64', '0'), ('80', '1')] * 4)

    def test_limits_are_unique_and_finite(self):
        target = dict(scene='a', height='1080', spp='16', rmse=0.1, mae=0.06)
        for rows in ([target, target], [dict(target, mae=float('inf'))]):
            with self.assertRaises(ValueError):
                bench.limits(rows)

    def test_keep_failed_confirmation_and_retry_next_tested_budget(self):
        def render(_exe, _source, budgets, count):
            self.assertEqual(count, 3)
            for n in budgets:
                yield dict(spp=n, wall_ms=1.5, rmse=0.12 if n == 8 else 0.04, mae=0.03)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / 'a-1080'
            source.mkdir()
            (source/'scene.json').write_text('{"width":1920,"height":1080}')
            args = SimpleNamespace(library=root, targets=root/'targets.csv', curve=root/'curve.csv',
                                   before=root, after=root, frames=3, refresh=False, output=root/'measured.csv')
            bench.write(args.targets, [dict(scene='a', height=1080, spp=n, rmse=err, mae=err)
                                       for n, err in [(16, .1), (64, .05)]])
            bench.write(args.curve, [dict(scene='a', height=1080, api=a, build=b, spp=n, rmse=err, mae=err)
                                     for a in ('dx12', 'vulkan') for b in ('before', 'after')
                                     for n, err in [(8, .08), (16, .04)]])
            with (patch.object(bench, 'measure', render), patch.object(bench, 'SCENES', ['a']),
                  patch.object(bench, 'HEIGHTS', [1080]), patch('builtins.print')):
                bench.compare(args)
            rows = bench.read(args.output)
            self.assertEqual(len(rows), 12)
            self.assertEqual(sum(int(r['passed']) for r in rows), 8)
            self.assertTrue(all(r['spp'] == '16' for r in rows if int(r['passed'])))


if __name__ == '__main__':
    unittest.main()
