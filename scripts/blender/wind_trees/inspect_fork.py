"""Controlled camera-14 tests on an Oak specimen, in a background session."""

from pathlib import Path
import json
import sys
import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
if not bpy.app.background:
    raise RuntimeError("Use a separate background process")
args = sys.argv[sys.argv.index("--") + 1 :]
d = Path(args[0]).resolve()
d.mkdir(exist_ok=True, parents=True)
s = bpy.context.scene
if "cpu" in args:
    s.cycles.device = "CPU"
else:
    pr = bpy.context.preferences.addons["cycles"].preferences
    pr.compute_device_type = "OPTIX"
    pr.refresh_devices()
    for dev in pr.devices:
        dev.use = dev.type == "OPTIX"
    s.cycles.device = "GPU" if any(dev.use for dev in pr.devices) else "CPU"
s.cycles.samples = 28
s.cycles.use_adaptive_sampling = False
s.render.resolution_percentage = 65
s.cycles.use_denoising = False
s.render.use_persistent_data = True
s.camera = next(o for o in s.objects if o.name.startswith("14"))
s.camera.data.dof.use_dof = False
if "locked" in args:
    from outdoors import analytic

    for obj in s.objects:
        if obj.type not in ("CAMERA", "LIGHT") and obj.get("species") != "Oak":
            obj.hide_render = True
    s.world = bpy.data.worlds.new("Test daylight")
    if not s.world.node_tree:
        s.world.use_nodes = True
    analytic(s)
    s.view_settings.exposure = 0.57
    s.view_settings.look = "AgX - Medium High Contrast"
    s.cycles.seed = 1
    s.cycles.max_bounces = 6
    s.cycles.diffuse_bounces = 3
    s.cycles.glossy_bounces = 3
    s.cycles.transmission_bounces = 5
    s.render.image_settings.color_mode = "RGB"
    bpy.ops.mesh.primitive_plane_add(size=240.0, location=(0.0, 0.0, -0.12))
    ground = bpy.context.object
    m0 = bpy.data.materials.new("soil")
    if not m0.node_tree:
        m0.use_nodes = True
    m0.node_tree.nodes.get("Principled BSDF").inputs[0].default_value = (0.068, 0.097, 0.041, 1.0)
    ground.data.materials.append(m0)

s.frame_set(1)
o = next(o for o in s.objects if o.get("part") == "Framework" and o.get("species") == "Oak")
m = o.data
mat = m.materials[0]
nt = mat.node_tree
bs = nt.nodes.get("Principled BSDF")
out = nt.get_output_node("CYCLES")
color = bs.inputs["Base Color"].links[0].from_socket


def shot(label, samples):
    s.cycles.samples = samples
    s.render.filepath = str((d / (label + ".png")).resolve())
    bpy.ops.render.render(write_still=True)
    print(label, flush=True)


if "raw" in args:
    shot("raw", 80)
if "locked" in args:
    for obj in s.objects:
        if obj.type in ("MESH", "LIGHT") and obj != o:
            obj.hide_render = True
    s.world = bpy.data.worlds.new("Neutral")
    if not s.world.node_tree:
        s.world.use_nodes = True
    s.world.node_tree.nodes.get("Background").inputs[0].default_value = (0.06, 0.061, 0.058, 1.0)
    print("Output", out.name, out.target, flush=True)
emit = nt.nodes.new("ShaderNodeEmission")
nt.links.new(emit.outputs[0], out.inputs[0])
if "color" in args:
    nt.links.new(color, emit.inputs[0])
    s.view_settings.exposure = 1.35
    shot("color", 8)
s.view_settings.exposure = 0.0
uvnode = nt.nodes.new("ShaderNodeTexCoord")
mult = nt.nodes.new("ShaderNodeVectorMath")
mult.operation = "MULTIPLY"
mult.inputs[1].default_value = (1.0, 2.0, 1.0)
nt.links.new(uvnode.outputs["UV"], mult.inputs[0])
checker = nt.nodes.new("ShaderNodeTexChecker")
checker.inputs["Scale"].default_value = 23
checker.inputs["Color1"].default_value = (0.76, 0.79, 0.79, 1.0)
checker.inputs["Color2"].default_value = (0.047, 0.081, 0.198, 1.0)
nt.links.new(mult.outputs[0], checker.inputs["Vector"])
nt.links.new(checker.outputs[0], emit.inputs[0])
shot("checker", 6)
p = np.empty((len(m.vertices), 3), "f")
m.vertices.foreach_get("co", p.ravel())
f = np.empty((len(m.polygons), 3), "i")
m.loops.foreach_get("vertex_index", f.ravel())
uv = np.empty((len(m.loops), 2), "f")
m.uv_layers[0].data.foreach_get("uv", uv.ravel())
uv = uv.reshape(-1, 3, 2)
positions = o.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
ep = np.empty_like(p)
positions.vertices.foreach_get("co", ep.ravel())
xf = np.array(s.camera.matrix_world.inverted() @ o.matrix_world, dtype="f")
focal = 1248.0 * s.camera.data.lens / s.camera.data.sensor_width
closest = np.full((351 * 624,), np.inf, "f")
index = np.zeros_like(closest, "i")
for k in range(0, len(f), 300000):
    v = f[k : k + 300000]
    pos = np.mean(ep[v], 1)
    q = pos @ xf[:3, :3].T + xf[:3, 3]
    depth = -q[:, 2]
    i = (312.0 + 0.5 * focal * q[:, 0] / depth).astype("i")
    j = (175.5 - 0.5 * focal * q[:, 1] / depth).astype("i")
    good = (i >= 0) & (i < 624) & (j >= 0) & (j < 351) & (depth > 0.018)
    ii = np.flatnonzero(good)
    loc = (i + 624 * j)[ii]
    np.minimum.at(closest, loc, depth[ii])
    mask = depth[ii] <= closest[loc]
    index[loc[mask]] = k + ii[mask]
report = {}
for label, (x0, y0, x1, y1) in [
    ("left", (185, 155, 337, 478)),
    ("trunk", (453, 413, 630, 654)),
    ("arm", (733, 144, 1062, 370)),
    ("outer", (1036, 12, 1204, 231)),
]:
    idx = index.reshape(351, -1)[y0 // 2 : y1 // 2, x0 // 2 : x1 // 2]
    idx = idx[idx > 0]
    if len(idx) == 0:
        continue
    v = ep[f[idx]]
    st = uv[idx].astype("d") * [1.0, 2.0]
    edge = v[:, 1:] - v[:, :1]
    a = np.linalg.norm(edge[:, 0], axis=1)
    b = np.sum(edge[:, 0] * edge[:, 1], axis=1) / np.maximum(a, 1.0e-12)
    c = np.linalg.norm(np.cross(edge[:, 0], edge[:, 1]), axis=1) / np.maximum(a, 1.0e-12)
    j0 = (st[:, 1] - st[:, 0]) / np.maximum(1.0e-12, a[:, None])
    j1 = (st[:, 2] - st[:, 0] - j0 * b[:, None]) / np.maximum(c[:, None], 1.0e-12)
    mat = np.stack([j0, j1], 1)
    sig = np.linalg.svd(mat, compute_uv=False)
    ratio = sig[:, 0] / np.maximum(1.0e-12, sig[:, 1])
    report[label] = dict(
        roi=[x0, y0, x1, y1],
        sampled_cells=len(idx),
        median=float(np.median(ratio)),
        p95=float(np.quantile(ratio, 0.95)),
        p99=float(np.quantile(ratio, 0.99)),
    )
    print(
        label,
        len(idx),
        "s1 s2",
        np.quantile(sig, [0.05, 0.5, 0.95], axis=0).round(2).tolist(),
        "aniso",
        np.quantile(ratio, [0.5, 0.95, 0.99]).round(2).tolist(),
        "flipped%",
        np.round(np.mean(np.linalg.det(mat) < 0) * 100, 3),
    )


(d / "stretch.json").write_text(json.dumps(report, indent=2), encoding="utf8")
