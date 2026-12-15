"""The distant representation must not move, hide or recolor landmarks."""
import unittest
import islands


def bounds(shape):
    points = [p for vertices, _, _ in shape.parts.values() for p in vertices]
    return [(min(axis), max(axis)) for axis in zip(*points)]


def ridges(shape):
    return {(paint, p) for paint in ("roof", "blue", "ink")
            for p in shape.parts[paint][0] if p[0] in range(-15, 16, 10)
            and p[2] in (-2, 6, 10, 18) and p[1] > 8}


def triangles(shape):
    return sum(len(indices) // 3 for _, _, indices in shape.parts.values())


class SkylineTest(unittest.TestCase):
    def test_filtered_deck_preserves_bounds_and_gap_integral(self):
        from filtered import Deck
        from meshes import Shape

        source = Shape()
        deck = Deck(4, .35, .78, .82, 10)
        deck.emit(source, "plank", 29, 1.94)
        proxy, values = deck.proxy("plank", 29, 1.94)
        for a, b in zip(bounds(source), bounds(proxy)):
            self.assertAlmostEqual(a[0], b[0])
            self.assertAlmostEqual(a[1], b[1])
        self.assertLess(triangles(proxy), triangles(source))
        positions, normals, indices = proxy.parts["plank"]
        dark_area = 0
        for i in range(0, len(indices), 3):
            face = indices[i:i + 3]
            if normals[face[0]][1] < .99:
                continue
            # The integral of a linear field over a triangle is its
            # vertex mean times the area. Each top triangle spans the width.
            z = [positions[j][2] for j in face]
            area = deck.width * (max(z) - min(z)) / 2
            dark_area += area * sum(1 - values[j][0] for j in face) / 3
        self.assertAlmostEqual(dark_area, 4 * 9 * .04)
        with self.assertRaises(ValueError):
            Deck(1, 1, .2, .1, 10)

    def test_pier_to_beacon_path_has_clearance_for_the_follow_camera(self):
        for seed in range(4):
            for distant in (False, True):
                shape = islands.village(seed, distant)
                for color in ("pine", "leaf"):
                    points, _, indices = shape.parts[color]
                    for i in range(0, len(indices), 3):
                        xs = [points[k][0] for k in indices[i:i+3]]
                        self.assertTrue(min(xs) >= 2 or max(xs) <= -2, (seed, color, xs))

    def test_horizon_keeps_all_roofs_pier_lighthouse_and_bounds(self):
        for seed in range(4):
            near = islands.village(seed)
            far = islands.village(seed, distant=True)
            self.assertEqual(len(ridges(near)), 14)
            self.assertEqual(ridges(near), ridges(far))
            self.assertEqual(bounds(near), bounds(far))
            for color in ("plank", "orange"):
                self.assertAlmostEqual(bounds_for(near, color)[2][1], bounds_for(far, color)[2][1])
            self.assertLess(triangles(far), triangles(near) // 2)


def bounds_for(shape, color):
    return [(min(axis), max(axis)) for axis in zip(*shape.parts[color][0])]
