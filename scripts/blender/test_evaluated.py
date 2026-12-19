"""Run with Blender's factory scene, after building the two Tileink workers."""
from pathlib import Path
import sys
import tempfile

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink
from tileink.scene import indexed_corners


def test_indexed_corners():
    corners = np.arange(6, dtype="i")
    points = np.array([0, 1, 2, 0, 2, 3], dtype="i")
    uv = np.zeros((6, 2), dtype="f")
    gather, indices = indexed_corners(corners, points, uv, True)
    assert len(gather) == 5  # Both triangles start at point zero.
    assert indices[::3].tolist() == [0, 1]
    assert np.array_equal(points[gather][indices], points)
    # A UV seam or split normals prevent sharing point 2 across loops.
    for smooth in (False, True):
        uv[4, 0] = float(smooth)
        gather, indices = indexed_corners(corners, points, uv, smooth)
        assert np.array_equal(gather[indices], corners)
    # Separate points stay separate even if they coincide in the bind pose.
    gather, indices = indexed_corners(corners, corners, uv, True)
    assert np.array_equal(gather[indices], corners)


def export(cache):
    graph = bpy.context.evaluated_depsgraph_get()
    size = [128, 128]
    return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)


def test_geometry(cache):
    # A node tree can emit mesh instances even if the host itself is empty.
    host = bpy.data.objects["Cube"]
    tree = bpy.data.node_groups.new("Array", "GeometryNodeTree")
    tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    line = tree.nodes.new("GeometryNodeMeshLine")
    line.inputs["Count"].default_value = 9
    cube = tree.nodes.new("GeometryNodeMeshCube")
    instances = tree.nodes.new("GeometryNodeInstanceOnPoints")
    output = tree.nodes.new("NodeGroupOutput")
    link = tree.links.new
    link(line.outputs["Mesh"], instances.inputs["Points"])
    link(cube.outputs["Mesh"], instances.inputs["Instance"])
    link(instances.outputs["Instances"], output.inputs["Geometry"])
    host.modifiers.new("Array", "NODES").node_group = tree
    first = export(cache)["objects"]
    assert len(first) == len({o["id"] for o in first}) == 9
    assert len({o["geometry"] for o in first}) == 1
    assert len({tuple(o["model"]) for o in first}) == 9
    assert all(o["material"]["count"] == 36 for o in first)
    line.inputs["Count"].default_value = 7
    assert len(export(cache)["objects"]) == 7
    realize = tree.nodes.new("GeometryNodeRealizeInstances")
    link(instances.outputs["Instances"], realize.inputs["Geometry"])
    link(realize.outputs["Geometry"], output.inputs["Geometry"])
    mesh, = export(cache)["objects"]
    assert mesh["material"]["count"] == 7 * 36
    bpy.data.objects.remove(host, do_unlink=True)

    # Compare deforming and transform-only simulations across a frame change,
    # without relying on a viewport update handler between exports.
    scene = bpy.context.scene
    scene.frame_set(1)
    bpy.ops.mesh.primitive_grid_add(x_subdivisions=8, y_subdivisions=8, location=(0, 0, 3))
    cloth = bpy.context.object
    cloth.modifiers.new("Cloth", "CLOTH")
    bpy.ops.mesh.primitive_cube_add(location=(3, 0, 3))
    body = bpy.context.object
    bpy.ops.rigidbody.object_add()
    before = sorted(export(cache)["objects"], key=lambda o: o["material"]["count"])
    box, grid = before
    initial = (cache.root / f"{grid['geometry']}.bin").read_bytes()
    for i in range(2, 10):
        scene.frame_set(i)
    current = {o["id"]: o for o in export(cache)["objects"]}
    moved, deformed = current[box["id"]], current[grid["id"]]
    assert moved["model"] != box["model"] and moved["geometry"] == box["geometry"]
    assert deformed["geometry"] != grid["geometry"]
    assert grid["pose"] is not None and grid["pose"] == deformed["pose"]
    assert grid["topology"] is not None and grid["topology"] == deformed["topology"]
    indices = np.fromfile(cache.root / f"{grid['topology']}.idx", dtype="<u4")
    assert len(indices) == grid["material"]["count"]
    assert np.array_equal(indices[::3], np.arange(len(indices) // 3))
    assert indices.max() < len(initial) // 32 < len(indices)
    assert (cache.root / f"{deformed['geometry']}.bin").read_bytes() != initial
    assert len(list(cache.root.glob("*.bin"))) == 2
    for obj in (cloth, body):
        bpy.data.objects.remove(obj, do_unlink=True)
    scene.frame_set(1)


def test_correspondence(cache):
    bpy.ops.mesh.primitive_plane_add()
    plane = bpy.context.object
    plane.shape_key_add(name="Basis")
    key = plane.shape_key_add(name="Lift")
    key.data[1].co.z += .1
    mesh = plane.data
    ids = mesh.attributes.new(name="id", type="INT", domain="POINT")
    for i, point in enumerate(ids.data):
        point.value = i

    def invalidate(scene, graph):
        cache.invalidate(graph)

    bpy.app.handlers.depsgraph_update_post.append(invalidate)
    try:
        first = export(cache)["objects"][0]
        key.value = 1.
        second = export(cache)
        pose = first["pose"]
        assert pose is not None and second["objects"][0]["pose"] == pose
        assert not second["reset"]
        assert first["topology"] is not None
        assert first["topology"] == second["objects"][0]["topology"]
        # Identical counts and connectivity, different point correspondence.
        ids.data[0].value, ids.data[1].value = 1, 0
        mesh.update()
        permuted = export(cache)
        assert permuted["reset"] and permuted["objects"][0]["pose"] != pose
        assert not (cache.root / f"{first['topology']}.idx").exists()
        mesh.uv_layers.active.data[0].uv.x += .125
        mesh.update()
        changed = export(cache)
        assert changed["reset"] and changed["objects"][0]["pose"] != permuted["objects"][0]["pose"]
    finally:
        bpy.app.handlers.depsgraph_update_post.remove(invalidate)
        bpy.data.objects.remove(plane, do_unlink=True)


def make_sheet():
    scene = bpy.context.scene
    scene.world = None
    scene.camera.location = (0, 0, 3)
    scene.camera.rotation_euler = (0, 0, 0)
    sun = bpy.data.objects["Light"]
    sun.data.type = "SUN"
    sun.data.energy = 3.
    sun.rotation_euler = (np.pi, 0, 0)
    bpy.ops.mesh.primitive_plane_add(size=2)
    sheet = bpy.context.object
    mat = bpy.data.materials.new("Thin sheet")
    if not mat.node_tree:
        mat.use_nodes = True
    sheet.data.materials.append(mat)
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    inputs = nodes.get("Principled BSDF").inputs
    inputs["Thin Wall"].default_value = True
    opacity = nodes.new("ShaderNodeAttribute")
    opacity.attribute_type = "OBJECT"
    opacity.attribute_name = "opacity"
    weight = nodes.new("ShaderNodeMath")
    weight.operation = "SUBTRACT"
    weight.inputs[0].default_value = 1.
    links.new(opacity.outputs["Fac"], weight.inputs[1])
    links.new(weight.outputs[0], inputs["Subsurface Weight"])
    pixels = np.ones((16, 16, 4), "f")
    pixels[:, :8, 3] = .2
    pixels[:, 8:, 3] = .8
    tex = nodes.new("ShaderNodeTexImage")
    tex.image = bpy.data.images.new("Mask", width=16, height=16, alpha=True)
    tex.image.pixels.foreach_set(pixels.ravel())
    mask = nodes.new("ShaderNodeMath")
    mask.operation = "ROUND"
    links.new(tex.outputs["Color"], inputs["Base Color"])
    links.new(tex.outputs["Alpha"], mask.inputs[0])
    links.new(mask.outputs[0], inputs["Alpha"])
    return sheet


def test_sheet(api, sheet, blend):
    worker = tileink.Worker(api)
    cache = tileink.SceneCache(worker.root)
    try:
        for mode in ("Hybrid", "Path"):
            for opacity in (1., .58):
                sheet["opacity"] = opacity
                sheet.update_tag()
                request = export(cache)
                item, = request["objects"]
                assert not cache.warnings
                if blend:
                    assert item["alpha_blend"] and "alpha_cutoff" not in item
                else:
                    assert item["alpha_cutoff"] == .5 and "alpha_blend" not in item
                assert abs(item["thin_diffuse"] - (1. - opacity)) < 1e-5
                request.update(samples=1, mode=mode, bounces=0, single_frame=True)
                worker.start(request)
                pixels, info = worker.receive()
                assert info["direct"] == ("Deferred" if mode == "Hybrid" else "Integrated")
                left = pixels[50:78, 24:40, :3].mean()
                right = pixels[50:78, 88:104, :3].mean()
                print(api, mode, opacity, left, right, flush=True)
                assert left < 1e-5 and np.isfinite(pixels).all()
                if opacity == 1.:
                    assert right < 1e-5
                else:
                    assert right > .05
    finally:
        worker.close()


tileink.register()
try:
    test_indexed_corners()
    bpy.context.scene.render.engine = "TILEINK"
    with tempfile.TemporaryDirectory() as folder:
        test_geometry(tileink.SceneCache(Path(folder)))
        test_correspondence(tileink.SceneCache(Path(folder)))
    sheet = make_sheet()
    for blend in (False, True):
        if blend:
            tree = sheet.active_material.node_tree
            image = next(n for n in tree.nodes if n.type == "TEX_IMAGE")
            tree.links.new(image.outputs["Alpha"], tree.nodes["Principled BSDF"].inputs["Alpha"])
        for backend in ("dx12", "vulkan"):
            test_sheet(backend, sheet, blend)
    print("PASS evaluated meshes and thin diffuse transmission")
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
