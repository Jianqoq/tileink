"""Run after reopening an authored study with Blender in background mode."""

from pathlib import Path
import json
import sys
import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from wind import set_inputs


def co(mesh):
    v = np.empty((len(mesh.vertices), 3), "f")
    mesh.vertices.foreach_get("co", v.ravel())
    if not np.isfinite(v).all():
        raise AssertionError("Non-finite position")
    return v


def layer(mesh, name, vector):
    a = np.empty((len(mesh.vertices), 3) if vector else len(mesh.vertices), "f")
    mesh.attributes[name].data.foreach_get("vector" if vector else "value", a.ravel())
    return a


def ids(mesh):
    a = np.empty(len(mesh.loops), "i")
    mesh.loops.foreach_get("vertex_index", a)
    return a


def component_check(mesh):
    edges = np.empty((len(mesh.edges), 2), "i")
    mesh.edges.foreach_get("vertices", edges.ravel())
    linked = np.arange(len(mesh.vertices), dtype="i")
    for _ in range(51):
        a = linked[edges[:, 0]]
        b = linked[edges[:, 1]]
        if np.array_equal(a, b):
            break
        np.minimum.at(linked, np.maximum(a, b), np.minimum(a, b))
        linked = linked[linked]
        linked = linked[linked]
    # Detect even a single isolated vertex, hanging edge or interior island.
    assert np.all(linked == linked[0]), "Detached skeleton"
    loops = np.empty(len(mesh.loops), "i")
    mesh.loops.foreach_get("edge_index", loops)
    assert np.all(np.bincount(loops, minlength=len(edges)) == 2), "Open junction"
    p = co(mesh)
    roi = np.flatnonzero((p[:, 2] > 0.28) & (p[:, 2] < 2.62))
    lengths = np.linalg.norm(p[edges[:, 0]] - p[edges[:, 1]], axis=1)
    mask = np.zeros(len(p), "?")
    mask[roi] = True
    mm = (np.median(lengths[mask[edges[:, 0]]]) * 1000.0).item()
    assert (lengths > 0).all()
    return round(mm, 4)


def continuous_bark(mesh):
    """Test the saved material and every primary UV split, ignoring splinters."""
    nt = mesh.materials[0].node_tree
    cycles = nt.get_output_node("CYCLES")
    standard = nt.get_output_node("ALL")
    assert standard != cycles and standard.is_active_output
    bs = cycles.inputs["Surface"].links[0].from_node
    assert bs.type == "BSDF_PRINCIPLED"
    assert nt.get_output_node("EEVEE").inputs["Surface"].links[0].from_node == bs
    basic = standard.inputs["Surface"].links[0].from_node
    assert basic.inputs["Base Color"].links[0].from_node.type == "TEX_IMAGE"

    def attributes(socket):
        found = set()
        stack = [socket]
        visited = set()
        while stack:
            s = stack.pop()
            for link in s.links:
                node = link.from_node
                if node in visited:
                    continue
                visited.add(node)
                if node.type == "ATTRIBUTE":
                    found.add(node.attribute_name)
                stack.extend(node.inputs)
        return found

    for slot in ("Base Color", "Roughness", "Normal"):
        required = {"collar", "wood_rest", "wood_planes"}
        assert not required - attributes(bs.inputs[slot]), (mesh.name, slot)
    uv = np.empty((len(mesh.loops), 2), "f")
    mesh.uv_layers.active.data.foreach_get("uv", uv.ravel())
    corners = ids(mesh)
    slot = np.empty(len(mesh.polygons), "i")
    mesh.polygons.foreach_get("material_index", slot)
    assert (slot <= 1).all() and "exposed wood" in mesh.materials[1].name
    # A repeated image can straddle an integer period without a seam. Any
    # other change at an edge must be completely covered by common bark.
    ref = np.full((len(mesh.vertices), 2), np.nan, "f")
    splits = np.zeros(len(ref), "?")
    for j in range(0, len(slot), 131072):
        sl = slice(j * 3, (j + 131072) * 3)
        mask = np.repeat(slot[j : j + 131072] == 0, 3)
        index = corners[sl][mask]
        coord = uv[sl][mask]
        need = ~np.isfinite(ref[index, 0])
        ref[index[need]] = coord[need]
        d = coord - ref[index]
        bad = np.max(np.abs(d - np.rint(d)), axis=1) > 2.0e-5
        splits[index[bad]] = True
    assert splits.any()
    weight = layer(mesh, "collar", False)
    uncovered = int(np.count_nonzero(weight[splits] < 0.999999))
    assert uncovered == 0, (mesh.name, uncovered, "exposed UV discontinuities")
    return dict(
        split_vertices=int(splits.sum()),
        uncovered=uncovered,
        channels=["albedo", "roughness", "normal"],
        portable_uv_albedo=True,
    )


def norm(x):
    return np.linalg.norm(x, axis=1)


def run():
    sc = bpy.context.scene
    result = dict(name=sc.name, blender=bpy.app.version_string, packed_images=0, trees={}, grass={})
    for image in bpy.data.images:
        if image.source == "VIEWER" or image.name == "Render Result":
            continue
        assert image.packed_file and image.size[0] > 0, (image.name, image.source)
        result["packed_images"] += 1
    trees = {}
    field = []
    for o in sc.objects:
        part = o.get("part")
        if part == "Grass":
            field.append(o)
        if o.get("species"):
            trees.setdefault(o["species"], {})[part] = o
    assert trees
    for k, parts in trees.items():
        assert set(parts) == {"Framework", "Branches", "Foliage"}
        frame = parts["Framework"]
        item = dict(
            seed=frame["growth_seed"],
            leaves=parts["Foliage"]["leaves"],
            triangles=sum(len(x.data.polygons) for x in parts.values()),
            framework_triangles=len(frame.data.polygons),
            median_lower_edge_mm=component_check(frame.data),
        )
        for obj in parts.values():
            assert len(obj.data.loops) == 3 * len(obj.data.polygons)
            data = np.empty(len(obj.data.loops) * 2, "f")
            obj.data.uv_layers.active.data.foreach_get("uv", data)
            assert np.isfinite(data).all()
            del data
        w = layer(frame.data, "collar", False)
        basis = layer(frame.data, "wood_planes", True)
        assert np.all((w >= 0) & (w <= 1)) and w.max() > 0.99
        np.testing.assert_allclose(basis[w > 0].sum(axis=1), 1.0, atol=2e-6)
        item["collar_vertices"] = int(np.count_nonzero(w > 0))
        item["connected_closed_frame"] = True
        item["continuous_bark"] = continuous_bark(frame.data)
        result["trees"][k] = item
        del w, basis
        print(k, item, flush=True)
    records = {}
    frames = (1, 34, 77, 109, 145)
    for n in frames:
        sc.frame_set(n)
        dg = bpy.context.evaluated_depsgraph_get()
        for k, parts in trees.items():
            data = result["trees"][k]
            obs = [parts[key] for key in ("Framework", "Branches", "Foliage")]
            objects = [o.evaluated_get(dg) for o in obs]
            for b, o in zip(obs, objects):
                assert len(o.data.vertices) == len(b.data.vertices)
                if n in (1, 77):
                    assert np.array_equal(ids(o.data), ids(b.data)), o.name
            frame, arms, canopy = objects
            assert np.array_equal(layer(frame.data, "wood_rest", True), layer(obs[0].data, "wood_rest", True))
            body = co(frame.data)
            rest = co(obs[0].data)
            base = rest[:, 2] < 0.042
            max_root = float(norm(body[base] - rest[base]).max(initial=0))
            assert max_root < 1.0e-6, (k, n, "moving base", max_root)
            data["root_max_m"] = max(data.get("root_max_m", 0), max_root)
            del rest
            a = co(arms.data)
            v = co(canopy.data)
            pairs = np.asarray(obs[1]["anchor_pairs"], "i").reshape(-1, 2)
            tips = np.asarray(obs[2]["tips"], "i")
            err = norm(a[pairs[:, 0]] - v[pairs[:, 1]]).max().item()
            assert err < 2.0e-5, (n, k, err)
            data["shoot_pairs"] = len(pairs)
            data["max_anchor_gap_m"] = max(data.get("max_anchor_gap_m", 0.0), float(err))
            if n == 1:
                records[k] = (v[tips], body[::67].copy(), a[pairs[:, 0]])
            else:
                old, wood, stem = records[k]
                for label, p0, p1 in [
                    ("leaf", old, v[tips]),
                    ("trunk", wood, body[::67]),
                    ("twig", stem, a[pairs[:, 0]]),
                ]:
                    mx = norm(p1 - p0).max().item()
                    if n == 145:
                        assert mx < 2.0e-6, (label, k, n, mx)
                        data["loop_max_m"] = max(data.get("loop_max_m", 0), float(mx))
                    else:
                        key = label + "_max_m"
                        data[key] = round(max(data.get(key, 0), float(mx)), 6)
                        assert mx > 0.002, (k, label, mx)
            del body, a, v
        for g in field:
            a = co(g.data)
            m = g.evaluated_get(dg).data
            b = co(m)
            w = layer(g.data, "tiller", True)[:, 2]
            locked = w == 0
            assert np.any(locked) and np.any(~locked)
            gap = float(norm(a[locked] - b[locked]).max(initial=0))
            assert gap < 1.0e-7
            data = result["grass"].setdefault(g.name, dict(root_max_m=0, triangles=len(m.polygons)))
            if n == 1:
                records[g.name] = b[::41].copy()
            else:
                mx = norm(records[g.name] - b[::41]).max().item()
                if n == 145:
                    assert mx < 2.0e-6
                    data["loop_max_m"] = float(mx)
                else:
                    assert mx > 0.003
                    data["tip_max_m"] = round(max(data.get("tip_max_m", 0), float(mx)), 6)
            del a, b, w
        print("Verified frame", n, flush=True)
    # Editing and restoring a seed must reproduce the exact original shape.
    for k, parts in trees.items():
        frame = parts["Framework"]
        data = result["trees"][k]
        tips = np.asarray(parts["Foliage"]["tips"], "i")

        def snap():
            frame.update_tag()
            dg = bpy.context.evaluated_depsgraph_get()
            f = parts["Foliage"].evaluated_get(dg)
            v = co(f.data)
            a = co(parts["Branches"].evaluated_get(dg).data)
            pairs = np.asarray(parts["Branches"]["anchor_pairs"], "i").reshape(-1, 2)
            assert norm(a[pairs[:, 0]] - v[pairs[:, 1]]).max() < 2.0e-5
            return v[tips]

        seed = frame["growth_seed"]
        set_inputs(frame.modifiers[0], {"Seed": (seed + 107) % 1000000})
        offset = norm(snap() - records[k][0])
        assert offset.mean() > 0.01
        data["seed_mean_change_m"] = round(float(offset.mean()), 6)
        set_inputs(frame.modifiers[0], {"Seed": seed})
        np.testing.assert_allclose(snap(), records[k][0], rtol=0.0, atol=2.0e-6)
        data["seed_restored"] = True
        set_inputs(frame.modifiers[0], {"Variation": 0.0})
        set_inputs(frame.modifiers[1], {"Strength": 0.0})
        np.testing.assert_allclose(snap(), co(parts["Foliage"].data)[tips], rtol=0.0, atol=2.0e-6)
        set_inputs(frame.modifiers[0], {"Seed": (seed + 201) % 1000000})
        np.testing.assert_allclose(snap(), co(parts["Foliage"].data)[tips], rtol=0.0, atol=2.0e-6)
        data["neutral_controls_verified"] = True
        print("Controls", k, data, flush=True)
    return result


if __name__ == "__main__":
    if not bpy.app.background:
        raise RuntimeError("Run validation on a fresh background process")
    out = run()
    target = Path(sys.argv[sys.argv.index("--") + 1])
    target.write_text(json.dumps(out, indent=2, ensure_ascii=False), encoding="utf8")
    print("Verified", target, flush=True)
