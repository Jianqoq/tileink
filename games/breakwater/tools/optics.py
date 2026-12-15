"""Generate the nested lenses used by the harbour transport benchmark."""
from math import sin, cos, pi
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'windglass' / 'tools'))
from meshes import Scene, Shape


def dielectric(scene, i, eta, roughness, absorption):
    material = scene.data["materials"][i]
    material["pbrMetallicRoughness"]["roughnessFactor"] = roughness
    material["extensions"] = {
        "KHR_materials_transmission": {"transmissionFactor": 1.0},
        "KHR_materials_ior": {"ior": eta},
        "KHR_materials_volume": {"thicknessFactor": 1.0,
                                 "attenuationColor": absorption, "attenuationDistance": 2.0},
    }
    scene.data["extensionsUsed"] = list(material["extensions"])


def lens(shape, material, radius):
    profile = [(-radius*cos(pi*j/40), radius*sin(pi*j/40)) for j in range(41)]
    shape.turn(material, 0, 0, 0, profile, 72)
    # The low-poly writer supplies a face normal by default. For the
    # dielectric the surface normal must agree on both sides of every seam.
    points, normals, _ = shape.parts[material]
    normals[:] = [tuple(v/radius for v in p) for p in points]


def make_lenses(nested=True):
    scene = Scene({"Polished": "ffffff", "Frosted": "ffffff", "Core": "ffffff",
                   "Brass": "d3883a", "Tile": "ddd9cc"})
    dielectric(scene, 0, 1.51, 0.02, [0.70, 0.93, 1.0] if nested else [1.0]*3)
    dielectric(scene, 1, 1.48, 0.39, [1.0, 0.87, 0.60])
    dielectric(scene, 2, 1.33, 0.03, [0.14, 0.70, 0.68])
    for sign, outer in [(-1, "Polished"), (1, "Frosted")]:
        x, z = sign*3.85, 57.0
        shape = Shape()
        lens(shape, outer, 1.42)
        scene.node(outer, shape, [x, 2.0, z])
        if nested:
            shape = Shape()
            lens(shape, "Core", 0.96)
            scene.node(outer+" liquid", shape, [x, 2.0, z])
        base = Shape()
        base.box("Tile", 0, -0.03, 0, 4.4, 0.40, 4.5)
        base.turn("Brass", 0, 0, 0, [(0.15, 1.0), (0.3, 0.65), (0.64, 0.6)], 36)
        scene.node(outer+" mount", base, [x, 0, z])
    return scene


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--solid", action="store_true", help="omit the tinted inner medium")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    name = "Solid.glb" if args.solid else "Lenses.glb"
    make_lenses(not args.solid).write(args.output or Path(__file__).resolve().parents[1] / "assets" / name)
