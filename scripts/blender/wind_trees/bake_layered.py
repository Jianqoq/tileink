"""Prepare an optional static Tileink replay in a separate JSON file.

Never edit the original manifest or asset files. Rebuild using the shot's
camera when changing the view substantially. No dynamic pose transport.
"""

import argparse
import copy
import json
from pathlib import Path

import numpy as np

if __package__:
    from .layered_foliage import bake, select
else:
    from layered_foliage import bake, select


def prepare(scene, source, write, sheets, width, pixels=None):
    """Partition static placement tables, keeping each transform exactly once.

    The writer takes an extension and contiguous array and returns a fresh
    integer file ID. Only explicitly supplied geometry IDs may be replaced.
    """
    result = copy.deepcopy(scene)
    if pixels is None or pixels == 0:
        return result
    if (scene.get("gpu_wind") or scene.get("gpu_poses")
            or any(frame.get("poses") for frame in scene.get("sequence", []))
            or any(obj.get("pose") is not None for obj in scene["objects"])):
        raise ValueError("Export a frozen pose before reducing foliage")
    objects = scene["objects"]
    if not sheets or not set(sheets) <= {obj["geometry"] for obj in objects}:
        raise ValueError("Specify existing thin-sheet geometry IDs")
    if any(obj.get("clusters") is not None or obj.get("topology") is None
           or obj.get("thin_diffuse") is None or obj.get("alpha_blend")
           or obj.get("alpha_cutoff") is not None or obj.get("sheet_transmission")
           or obj["material"].get("glass") or any(obj["material"].get("emission", []))
           for obj in objects if obj["geometry"] in sheets):
        raise ValueError("Expected indexed, non-emitting, opaque-coverage diffuse sheets")
    next_id = max(obj["id"] for obj in objects) + 1
    baked = {}
    radii = {}
    saved = 0

    def read(key, ext, dtype, cols):
        if not isinstance(key, int) or key < 0:
            raise ValueError("Invalid asset ID")
        return np.memmap(source / f"{key}.{ext}", dtype, "r").reshape(-1, cols)

    def radius(key):
        if key not in radii:
            points = read(key, "bin", "<f4", 8)[:, :3]
            radii[key] = float(np.linalg.norm(np.max(abs(points), axis=0)))
        return radii[key]

    def replace(obj, copies):
        nonlocal saved
        key = obj["geometry"]
        if key not in sheets:
            return
        layout = obj["topology"]
        tau = obj["thin_diffuse"]
        signature = (key, layout, tau)
        if signature not in baked:
            vertices = read(key, "bin", "<f4", 8)
            faces = read(layout, "idx", "<u4", 3)
            if faces.size != obj["material"]["count"]:
                raise ValueError("Face count does not match the selected material")
            proxy = bake(vertices, faces, tau, width)
            if proxy is None:
                baked[signature] = None
            else:
                v, f, t, _ = proxy
                baked[signature] = (write("bin", v), write("idx", f), t, f.size)
        if baked[signature] is not None:
            geometry, topology, transmission, count = baked[signature]
            saved += copies * ((obj["material"]["count"] - count) // 3)
            obj.update(geometry=geometry, topology=topology, thin_diffuse=transmission)
            obj["material"]["count"] = count

    def choose(parts, transforms):
        bound = max(radius(obj["geometry"]) for obj in parts)
        return select(transforms, scene["view"], scene["size"][1], scene["fov"],
                      bound, width, pixels)

    # The prototype model itself is a rendered instance in this replay format.
    placements = []
    handled = set()
    for table, first, count in scene.get("placements", []):
        parts = objects[first:first + count]
        if not any(obj["geometry"] in sheets for obj in parts):
            placements.append([table, first, count])
            continue
        if len(parts) != count or first < 0 or any(obj["model"] != parts[0]["model"] for obj in parts):
            raise ValueError("Expected a common transform for each group of prototype parts")
        slots = range(first, first + count)
        if handled.intersection(slots):
            raise ValueError("Overlapping placement tables cannot be split independently")
        handled.update(slots)
        transforms = np.vstack((np.asarray(parts[0]["model"], dtype="<f4"),
                                read(table, "xforms", "<f4", 16)))
        level = choose(parts, transforms)
        if not level.any():
            placements.append([table, first, count])
            continue
        for reduced in (False, True):
            group = transforms[level == reduced]
            if not len(group):
                continue
            batch = copy.deepcopy(parts)
            for obj in batch:
                obj["model"] = group[0].tolist()
                if reduced:
                    replace(obj, len(group))
            if reduced and not level.all():
                start = len(result["objects"])
                for obj in batch:
                    obj["id"] = next_id
                    next_id += 1
                result["objects"].extend(batch)
            else:
                start = first
                result["objects"][first:first + count] = batch
            if len(group) > 1:
                placements.append([write("xforms", group[1:]), start, count])
    if "placements" in scene:
        result["placements"] = placements
    for i, obj in enumerate(objects):
        if i not in handled and obj["geometry"] in sheets:
            if choose([obj], np.array([obj["model"]], dtype="<f4"))[0]:
                replace(result["objects"][i], 1)
    if "expanded_triangles" in result:
        result["expanded_triangles"] -= saved
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scene", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--assets", type=Path, help="Defaults to the manifest directory")
    parser.add_argument("--sheet", type=int, action="append", default=[])
    parser.add_argument("--cell", type=float, help="Nominal sheet diameter in local mesh units")
    parser.add_argument("--pixels", type=float, default=0., help="Zero keeps original geometry")
    args = parser.parse_args()
    if args.pixels and (not args.cell or not args.sheet):
        parser.error("Supply --sheet and --cell to enable reconstruction")
    if args.output.exists():
        parser.error("Choose a new output manifest")
    root = args.assets or args.scene.parent
    keys = (int(p.stem) for p in root.iterdir() if p.stem.isdecimal())
    last = max(keys, default=0)

    def write(ext, data):
        nonlocal last
        last += 1
        if last > 0xffffffff:
            raise ValueError("Asset ID range exhausted")
        with (root / f"{last}.{ext}").open("xb") as stream:
            data.astype(data.dtype.newbyteorder("<"), copy=False).tofile(stream)
        return last

    manifest = json.loads(args.scene.read_bytes())
    result = prepare(manifest, root, write, set(args.sheet), args.cell, args.pixels)
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(result, out, allow_nan=False)


if __name__ == "__main__":
    main()
