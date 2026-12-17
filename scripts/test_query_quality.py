import unittest

from query_quality import compare, convergence, metrics, SPP


class Quality(unittest.TestCase):
    def test_convergence_uses_all_rates(self):
        self.assertAlmostEqual(convergence([n ** -.5 for n in SPP]), -.5)
        for curve in ([1] * len(SPP), [1, 0], [1, 1, 1, 1, 1, 1, .125]):
            with self.assertRaises(ValueError):
                convergence(curve)

    def test_moments_reject_corruption(self):
        row = dict(rmse=5, bias=-3, variance=16)
        self.assertEqual(metrics(row, row), row)
        for change in (dict(variance=17), dict(bias=float("nan")), dict(rmse=-5)):
            with self.assertRaises(ValueError):
                metrics(row | change, row)

    def test_backend_comparison_is_keyed(self):
        base = dict(a=dict(x=.3), b=dict(x=.1))
        self.assertEqual(compare(base, dict(reversed(list(base.items()))), 0), 0)
        for changed in (dict(a=dict(x=.3)), base | dict(b=dict(x=.2))):
            with self.assertRaises(ValueError):
                compare(base, changed, .01)
