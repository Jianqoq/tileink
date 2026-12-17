"""Guard against silently comparing incomplete or inconsistent GPU captures."""
import unittest

from light_quality import path_checks


class PathChecks(unittest.TestCase):
    def test_measured_layers_and_failures(self):
        text = """test light_secondary::light_secondary_boundary_sides_and_mapped_vertices ... ok
test light_secondary::light_secondary_compacts_nested_boundaries_and_tracks_probability ... ok
layer 0 valid 6384 reflected 6384 energy 0.307 axis 0.0
layer 1 valid 12000 reflected 400 energy 0 axis 0.01
layer 2 valid 8916 reflected 8916 energy 0 axis 0.27
layer 3 valid 8916 reflected 8916 energy 0 axis -0.27
layer 4 valid 12000 reflected 150 energy 0 axis 0.01
layer 5 valid 5000 reflected 5000 energy 0 axis 0.02"""
        self.assertEqual(path_checks("valid", text)["ggx.albedo"], 0.307)
        for before, after in [("layer 5", "layer 4"), ("layer 2", "skipped"), ("0.307", "nan"),
                              ("6384", "7300"), ("8916", "6400"), ("-0.27", "0.27"),
                              ("400", "150"), ("... ok", "... ignored")]:
            with self.subTest(before=before), self.assertRaises(ValueError):
                path_checks("invalid", text.replace(before, after))
