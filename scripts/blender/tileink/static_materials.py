"""Material fallbacks for the standalone player's static render-graph snapshot."""
from contextlib import ExitStack, contextmanager

import bpy
import numpy as np

from .scene import SceneCache, incoming, surface

# The bake has two samples per axis and needs a float RGBA scratch image.
# Bound generated charts separately from the user's original image assets.
_CHART_EDGE = 4096


def _source(socket):
    if socket and socket.is_linked and socket.links[0].is_valid:
        return socket.links[0].from_socket
    return None


def _color_source(socket, depth=0):
    """Follow tint operations only. Never select an image by name, or use a mask."""
    link = _source(socket)
    if link is None or depth >= 32 or link.node.mute:
        return None
    node = link.node
    if node.type == "TEX_IMAGE":
        vector = _source(node.inputs["Vector"])
        if (link.name == "Color" and node.image and node.projection == "FLAT"
                and node.extension == "REPEAT" and node.image.colorspace_settings.name == "sRGB"
                and (vector is None or (vector.node.type == "TEX_COORD" and vector.name == "UV"))):
            return node
    elif node.type == "HUE_SAT":
        return _color_source(node.inputs["Color"], depth + 1)
    elif node.type in {"MIX", "MIX_RGB"} and node.blend_type == "MULTIPLY":
        if node.type == "MIX" and node.data_type != "RGBA":
            return None
        pins = [s for s in node.inputs if s.enabled]
        if len(pins) != 3:
            return None
        factor, a, b = pins
        if not factor.is_linked and factor.default_value == 1:
            return _color_source(a, depth + 1) or _color_source(b, depth + 1)
    return None


def _inputs(socket):
    pending = [socket]
    seen = set()
    while pending:
        link = _source(pending.pop())
        if link is None or link in seen:
            continue
        seen.add(link)
        yield link
        pending.extend(s for s in link.node.inputs if s.enabled and s.is_linked)


class StaticCache(SceneCache):
    def closure(self, obj, mat, node, images, result):
        data, options = super().closure(obj, mat, node, images, result)
        if (not node or node.type != "BSDF_PRINCIPLED" or "texture" in data
                or obj.type != "MESH" or not obj.data.uv_layers.active):
            return data, options
        pin = node.inputs["Base Color"]
        tex = _color_source(pin)
        if tex and not any(link.node.type in {"GROUP", "TEX_IMAGE"} and link.node != tex
                           for link in _inputs(pin)):
            data.update(texture=self.image_map(tex, images, "color"), color=[1.] * 3)
            self.warnings.discard(f"{mat.name}: unsupported link on Base Color")
            self.warnings.add(f"{mat.name}: retained the UV color texture without procedural tint")
        return data, options


def _static_color(mat):
    if not mat or not mat.node_tree:
        return False
    bsdf = surface(mat.node_tree, "OUTPUT_MATERIAL")
    if not bsdf or bsdf.type != "BSDF_PRINCIPLED":
        return False
    pin = bsdf.inputs["Base Color"]
    if _source(pin) is None or incoming(pin).type == "TEX_IMAGE":
        return False
    # The temporary UV must not affect the field. A separate scene cannot
    # reproduce camera, light-path, or per-instance inputs.
    for link in _inputs(pin):
        n = link.node
        if n.type == "NEW_GEOMETRY" and link.identifier in {"Position", "Normal", "True Normal"}:
            continue
        if n.type == "ATTRIBUTE" and n.attribute_type == "GEOMETRY":
            continue
        if n.type == "TEX_IMAGE" and n.image and n.inputs["Vector"].is_linked:
            continue
        if n.type not in {"TEX_NOISE", "TEX_VORONOI", "SEPXYZ", "COMBXYZ", "RGB", "VALUE",
                          "MATH", "VECT_MATH", "MIX", "MIX_RGB", "HUE_SAT", "VALTORGB", "REROUTE"}:
            return False
    return True


def _grid(mesh):
    """Prove that a point-index UV chart covers the entire mesh exactly once."""
    count = len(mesh.polygons)
    if not count or len(mesh.loops) != 4 * count:
        return None
    # First quad contains points 0, 1, width, width + 1 in winding order.
    width = max(mesh.polygons[0].vertices) - 1
    if width < 2:
        return None
    height, remainder = divmod(len(mesh.vertices), width)
    if remainder or height < 2 or count != (width - 1) * (height - 1):
        return None
    loops = np.empty(count * 4, "i")
    mesh.polygons.foreach_get("loop_total", loops[:count])
    if not np.all(loops[:count] == 4):
        return None
    mesh.loops.foreach_get("vertex_index", loops)
    first = np.arange(height - 1, dtype="i")[:, None] * width + np.arange(width - 1, dtype="i")
    offsets = (0, 1, width + 1, width) if loops[1] == 1 else (0, width, width + 1, 1)
    if any(not np.array_equal(loops[i::4].reshape(first.shape), first + offset)
           for i, offset in enumerate(offsets)):
        return None
    return width, height, loops


def _bake(obj, mesh, image):
    """Evaluate just the base-color socket. No lights, illumination or view transform."""
    with ExitStack() as stack:
        scene = bpy.data.scenes.new("Tileink material bake")
        stack.callback(bpy.data.scenes.remove, scene)
        scene.render.engine = "CYCLES"
        scene.cycles.device = "CPU"
        scene.cycles.samples = 1
        scene.cycles.use_denoising = scene.cycles.use_adaptive_sampling = False
        temp = bpy.data.objects.new("Tileink material input", mesh)
        stack.callback(bpy.data.objects.remove, temp, do_unlink=True)
        temp.matrix_world = obj.matrix_world
        scene.collection.objects.link(temp)
        layer = scene.view_layers[0]
        layer.objects.active = temp
        temp.select_set(True, view_layer=layer)
        tree = mesh.materials[0].node_tree
        output = next(n for n in tree.nodes if n.type == "OUTPUT_MATERIAL" and n.is_active_output)
        bsdf = incoming(output.inputs["Surface"])
        emit = tree.nodes.new("ShaderNodeEmission")
        tree.links.new(_source(bsdf.inputs["Base Color"]), emit.inputs["Color"])
        tree.links.new(emit.outputs[0], output.inputs["Surface"])
        width, height = image.size
        scratch = bpy.data.images.new("Tileink supersampled field", width=2 * width, height=2 * height,
                                      float_buffer=True, alpha=False)
        stack.callback(bpy.data.images.remove, scratch)
        texture = tree.nodes.new("ShaderNodeTexImage")
        texture.image = scratch
        tree.nodes.active = texture
        with bpy.context.temp_override(scene=scene, view_layer=layer, active_object=temp,
                                       selected_objects=[temp], selected_editable_objects=[temp]):
            state = bpy.ops.object.bake(type="EMIT", target="IMAGE_TEXTURES", use_clear=True,
                                       margin=4, margin_type="EXTEND")
            if "FINISHED" not in state:
                raise RuntimeError("Cycles could not evaluate the base color")
        # Filter the footprint in linear RGB before the exporter encodes
        # the chart as sRGB. Only the smaller image reaches the renderer.
        samples = np.empty((height, 2, width, 2, 4), "f")
        scratch.pixels.foreach_get(samples.ravel())
        image.pixels.foreach_set(samples.mean(axis=(1, 3)).ravel())
        image.update()
        texture.image = image
        tree.nodes.remove(emit)
        tree.links.new(bsdf.outputs[0], output.inputs["Surface"])
        tree.links.new(texture.outputs["Color"], bsdf.inputs["Base Color"])


def _chart(stack, obj, grid, edge):
    width, height, loops = grid
    w, h = min(edge, width + 4), min(edge, height + 4)
    source = obj.data
    image = bpy.data.images.new("Tileink base color", width=w, height=h,
                                float_buffer=True, alpha=False)
    stack.callback(bpy.data.images.remove, image)
    material = source.materials[0].copy()
    stack.callback(bpy.data.materials.remove, material)
    mesh = source.copy()
    stack.callback(bpy.data.meshes.remove, mesh)
    mesh.materials[0] = material
    uvs = mesh.uv_layers.new(name="Tileink material", do_init=False)
    # Place the extreme vertices on texel centers with a two-texel border.
    uv = np.empty((loops.size, 2), "f")
    uv[:, 0] = (2.5 + (loops % width) * ((w - 5) / (width - 1))) / w
    uv[:, 1] = (2.5 + (loops // width) * ((h - 5) / (height - 1))) / h
    uvs.data.foreach_set("uv", uv.ravel())
    del uv
    mesh.update()
    _bake(obj, mesh, image)
    obj.data = mesh
    stack.callback(setattr, obj, "data", source)


@contextmanager
def baked_fields(scene, edge, warnings):
    """Install temporary diffuse charts for a single static export, then restore the source."""
    with ExitStack() as stack:
        if bpy.app.build_options.cycles and (edge == 0 or edge >= 6):
            for obj in list(scene.objects):
                if (obj.type != "MESH" or obj.hide_render or obj.modifiers or obj.library
                        or obj.data.library or obj.data.users != 1 or obj.data.uv_layers
                        or obj.data.shape_keys or len(obj.material_slots) != 1
                        or obj.material_slots[0].link != "DATA"
                        or not _static_color(obj.data.materials[0])):
                    continue
                grid = _grid(obj.data)
                if grid is None:
                    continue
                try:
                    with ExitStack() as attempt:
                        _chart(attempt, obj, grid, min(edge or _CHART_EDGE, _CHART_EDGE))
                        stack.enter_context(attempt.pop_all())
                except RuntimeError as error:
                    warnings.add(f"{obj.name}: using the unbaked material ({error})")
        yield
