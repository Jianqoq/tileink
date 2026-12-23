"""Small CPU checks for the optional frozen foliage bake."""

import copy
import json
from pathlib import Path
import tempfile
import unittest

import numpy as np

if __package__:
    from .bake_layered import prepare
    from .layered_foliage import _fit, bake, select
else:
    from bake_layered import prepare
    from layered_foliage import _fit, bake, select


def sheets():
    face = np.array([[.1, .1, .1, 0, 0, 1, 0, 0], [.2, .1, .1, 0, 0, 1, 1, 0],
                     [.2, .2, .1, 0, 0, 1, 1, 1], [.1, .2, .1, 0, 0, 1, 0, 1]], "f4")
    other = face.copy()
    other[:, 2] += .002
    other[:, 5] = -1
    return np.vstack((face, other)), np.array([[0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6]], "u4")


def model(distance):
    m = np.eye(4)
    m[2, 3] = -distance
    return m.flatten(order="F").tolist()


class LayeredFoliage(unittest.TestCase):
    def test_two_independent_layers(self):
        # Two sheets cover one half of a unit projection each. A quarter is clear.
        q = np.zeros((2, 13))
        q[:, 0] = .5
        for tau in (0., .2, 1.):
            _, transmitted, covered = _fit(q, np.ones((1, 3)), np.array([[0., 0., 1.]]),
                                           np.array([0]), np.array([2]), tau)
            self.assertAlmostEqual(covered, .75)
            self.assertAlmostEqual(transmitted, .5 * tau + .25 * tau ** 2)

    def test_opposite_sheets_preserve_winding_and_atlas(self):
        v, f = sheets()
        old = v.copy()
        reduced, indices, t, stats = bake(v, f, .3, 1.)
        self.assertEqual(stats["patches"], 1)
        self.assertEqual(indices.shape, (2, 3))
        self.assertTrue(0 < t < .3)
        p, q, r = reduced[indices[0], :3]
        self.assertGreater(np.dot(np.cross(q - p, r - p), reduced[0, 3:6]), 0)
        self.assertTrue(np.all((reduced[:, 6:] >= 0) & (reduced[:, 6:] <= 1)))
        np.testing.assert_array_equal(old, v)
        self.assertIsNone(bake(v, f, .3, .05))

    def test_preserve_large_components_and_reject_bad_indices(self):
        v, f = sheets()
        large = v[:4].copy()
        large[:, :3] *= 20
        vertices = np.vstack((v, large))
        faces = np.vstack((f, f[:2] + 8))
        new, indices, _, _ = bake(vertices, faces, .3, 1.)
        np.testing.assert_array_equal(new[indices[-2:]], vertices[faces[-2:]])
        with self.assertRaises(ValueError):
            bake(v, faces, .3, 1.)

    def test_units_and_direction_do_not_select_a_species(self):
        vertices, faces = sheets()
        rotation = np.array([[0, 1, 0], [0, 0, 1], [1, 0, 0]], dtype="f4")
        changed = vertices.copy()
        changed[:, :3] = (vertices[:, :3] @ rotation) * 8
        changed[:, 3:6] = vertices[:, 3:6] @ rotation
        base, _, tau, stats = bake(vertices, faces, .42, 1.)
        rotated, _, new_tau, new_stats = bake(changed, faces, .42, 8.)
        self.assertAlmostEqual(tau, new_tau, places=6)
        self.assertEqual(stats, new_stats)
        np.testing.assert_allclose(rotated[:, :3], (base[:, :3] @ rotation) * 8, atol=1e-5)
        np.testing.assert_allclose(rotated[:, 3:6], base[:, 3:6] @ rotation, atol=1e-5)

    def test_projection_and_default(self):
        m = np.asarray([model(1), model(40), model(400), model(400)])
        m[3, 0] = 10
        args = (m, model(0), 200, np.pi / 2, 2., 1.)
        self.assertFalse(select(*args).any())
        self.assertFalse(select(*args, 0.).any())
        np.testing.assert_array_equal(select(*args, .5), [False, False, True, False])

    def test_scene_partition_is_lossless_and_explicit(self):
        obj = dict(id=5, model=model(1), geometry=7, topology=8,
                   thin_diffuse=.3, material=dict(count=12))
        scene = dict(objects=[obj], placements=[[9, 0, 1]], size=[300, 200],
                     fov=np.pi / 2, view=model(0), expanded_triangles=12)
        before = copy.deepcopy(scene)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            v, f = sheets()
            v.tofile(root / "7.bin")
            f.tofile(root / "8.idx")
            np.array([model(300), model(400)], "f4").tofile(root / "9.xforms")
            writes = {}

            def store(ext, data):
                writes[ext] = data
                return 10 + len(writes)

            self.assertEqual(prepare(scene, root, store, {7}, 1.), before)
            self.assertFalse(writes)
            result = prepare(scene, root, store, {7}, 1., .5)
            self.assertEqual(result["expanded_triangles"], 8)
            self.assertEqual(len(result["placements"]), 1)
            self.assertEqual([o["model"] for o in result["objects"]], [model(1), model(300)])
            np.testing.assert_array_equal(writes["xforms"], [model(400)])
            self.assertEqual(json.loads(json.dumps(result))["objects"][0], obj)
            self.assertEqual(scene, before)
            with self.assertRaises(ValueError):
                prepare(dict(scene, gpu_poses=[{}]), root, store, {7}, 1., .5)
            with self.assertRaises(ValueError):
                prepare(dict(scene, objects=[dict(obj, alpha_cutoff=.5)]), root, store, {7}, 1., .5)


if __name__ == "__main__":
    unittest.main()
