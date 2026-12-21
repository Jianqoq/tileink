"""Large evaluated meshes. Run in a factory-startup background Blender."""
from pathlib import Path
import tempfile
import sys

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink
from tileink import scene as bridge


def test_local_seams():
    # A single UV discontinuity must not force a whole smooth stream to
    # use its corner count. The second point has distinct signed zero UVs.
    points = np.array([0, 1, 2, 0, 2, 3, 0, 3, 1], dtype="i")
    corners = np.arange(len(points), dtype="i")
    uv = np.zeros((len(points), 2), "f")
    uv[8, 0] = -0.
    for leading in (False, True):
        gather, index = bridge.indexed_corners(corners, points, uv, True, leading=leading)
        assert index[1] != index[8] and index[2] == index[4] and index[5] == index[7]
        assert len(gather) == (7 if leading else 5)
        if leading:
            np.testing.assert_array_equal(index[::3], np.arange(3))
        np.testing.assert_array_equal(points[gather][index], points)
        np.testing.assert_array_equal(uv[gather][index].view("u4"), uv.view("u4"))
        gather, index = bridge.indexed_corners(corners, points, uv, False, leading=leading)
        np.testing.assert_array_equal(gather[index], corners)


def test_boundaries():
    # Exercise the production boundary without creating millions of triangles.
    limit = bridge.POSE_VERTEX_LIMIT // 3
    indices = np.arange(limit + 1, dtype="i")
    assert [len(x) for x in bridge.pose_batches(indices[:-1], None, None)] == [limit]
    assert [len(x) for x in bridge.pose_batches(indices, None, None)] == [limit, 1]
    fixed = list(bridge.pose_batches(indices, None, 31))
    assert len(fixed) == 2 and len(fixed[0]) % 31 == 0
    np.testing.assert_array_equal(np.concatenate(fixed), indices)


def test_packed_streams():
    # Many small smooth triangles have fewer unique vertices than corners.
    # Test both sides of a packet boundary, including noncontiguous slots.
    old = bridge.POSE_VERTEX_LIMIT
    bridge.POSE_VERTEX_LIMIT = 12
    try:
        tri = np.arange(3 * 24, dtype="i").reshape(-1, 3)
        loops = np.tile(np.array([0, 1, 2, 0, 2, 3], "i"), 12)
        uv = np.zeros((len(loops), 2), "f")
        faces = np.r_[0:10, 14:24]
        parts = list(bridge.packed_layouts(faces, tri, loops, uv))
        assert [len(ids) for _, ids in parts] == [36, 24]
        for split in (False, True):
            if split:
                uv[0, 0] = 1.
            parts = list(bridge.packed_layouts(faces, tri, loops, uv))
            assert all(0 < len(gather) <= 12 for gather, _ in parts)
            corners = np.concatenate([gather[ids] for gather, ids in parts])
            expected = tri[faces].ravel()
            np.testing.assert_array_equal(loops[corners], loops[expected])
            np.testing.assert_array_equal(uv[corners], uv[expected])
    finally:
        bridge.POSE_VERTEX_LIMIT = old


def exported(cache):
    bpy.context.view_layer.update()
    graph = bpy.context.evaluated_depsgraph_get()
    size = [128, 128]
    return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)


def restore(cache, objects):
    result = []
    for obj in objects:
        v = np.fromfile(cache.root / f"{obj['geometry']}.bin", '<f4').reshape(-1, 8)
        if obj.get('pose'):
            assert len(v) <= bridge.POSE_VERTEX_LIMIT
        if obj['topology']:
            i = np.fromfile(cache.root / f"{obj['topology']}.idx", '<u4')
            if bpy.context.scene.tileink.mode == "Hybrid":
                np.testing.assert_array_equal(i[::3], np.arange(len(i) // 3))
            v = v[i]
        assert len(v) == obj['material']['count']
        result.append(v.reshape(-1, 3, 8))
    return np.concatenate(result)


def test_parts(root):
    scene = bpy.context.scene
    obj = bpy.data.objects['Cube']
    mesh = obj.data
    attrs = mesh.attributes.new("tileink_cluster", "INT", "FACE")
    attrs.data.foreach_set("value", np.array([11, 28, 9, 11, 28, 9], 'i'))
    # Shape keys require a persistent pose. Use the same corners and UVs as
    # the ordinary one-stream export, including the cube's split UVs.
    obj.shape_key_add(name='Basis')
    key = obj.shape_key_add(name='Shift')
    key.value = 0.
    key.data[0].co.z += .27
    original = tileink.SceneCache(root / 'one')
    split = tileink.SceneCache(root / 'many')
    for cache in (original, split):
        cache.root.mkdir(exist_ok=True)
    reference = exported(original)['objects']
    assert len(reference) == 1 and reference[0]['pose']
    expected = restore(original, reference)
    # Shrink the cap only for this fixture to traverse the production path.
    bridge.POSE_VERTEX_LIMIT = 15
    first = exported(split)
    objs = first['objects']
    assert len(objs) == 3
    assert len({o['pose'] for o in objs}) == len({o['id'] for o in objs}) == 3
    np.testing.assert_array_equal(restore(split, objs), expected)
    key.value = .625
    split.geometry.clear()
    second = exported(split)
    assert not second['reset']
    for a, b in zip(objs, second['objects'], strict=True):
        assert a['geometry'] != b['geometry']
        for field in ('id', 'pose', 'topology'):
            assert a[field] == b[field]
    moved = restore(split, second['objects'])
    assert not np.array_equal(moved[:, :, :3], expected[:, :, :3])
    np.testing.assert_array_equal(moved[:, :, 6:], expected[:, :, 6:])
    scene.tileink.ray_geometry = "RtxMegaGeometry"
    scene.tileink.cluster_source = "Fixed"
    scene.tileink.cluster_triangles = 2
    scene.tileink.cluster_vertices = 6
    fixed = exported(split)['objects']
    assert [o['material']['count'] for o in fixed] == [12, 12, 12]
    np.testing.assert_array_equal(restore(split, fixed), moved)
    scene.tileink.cluster_source = "Mesh"
    labeled = exported(split)['objects']
    assert len(labeled) == 3
    labels = np.repeat([11, 28, 9, 11, 28, 9], 2)
    for part, label in zip(labeled, sorted(set(labels)), strict=True):
        block = np.fromfile(split.root / f"{part['clusters']}.cls", '<u4')
        np.testing.assert_array_equal(block, [label] * 4)
        np.testing.assert_array_equal(restore(split, [part]), moved[labels == label])
    assert len(list(split.root.glob("*.bin"))) == 3
    assert len(list(split.root.glob("*.cls"))) == 3
    try:
        list(bridge.pose_batches(np.arange(6), np.zeros(6, 'i'), None))
    except ValueError as exc:
        assert 'capacity' in str(exc)
    else:
        raise AssertionError("A custom cluster was silently split")
    scene.tileink.ray_geometry = "Tileink"
    scene.tileink.mode = "Path"
    path = exported(split)
    assert path["reset"]
    np.testing.assert_array_equal(restore(split, path["objects"]), moved)
    scene.tileink.mode = "Hybrid"
    hybrid = exported(split)
    assert hybrid["reset"]
    np.testing.assert_array_equal(restore(split, hybrid["objects"]), moved)
    obj.shape_key_clear()
    split.geometry.clear()
    static = exported(split)['objects']
    assert len(static) == 1 and static[0]['pose'] is None
    np.testing.assert_array_equal(restore(split, static), expected)
    assert not split.layouts and not list(split.root.glob("*.idx"))


if __name__ == '__main__':
    capacity = bridge.POSE_VERTEX_LIMIT
    tileink.register()
    try:
        bpy.context.scene.render.engine = 'TILEINK'
        test_local_seams()
        test_boundaries()
        test_packed_streams()
        with tempfile.TemporaryDirectory() as folder:
            test_parts(Path(folder))
        print("PASS evaluated pose stream boundaries, clusters and correspondence")
    finally:
        bridge.POSE_VERTEX_LIMIT = capacity
        bpy.context.scene.render.engine = 'CYCLES'
        tileink.unregister()
