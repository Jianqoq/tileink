"""Export local-space geometry per material slot and track evaluated poses."""
import hashlib
import math
import numpy as np

from . import poses


def principled_reflection(ior, level, transmissive):
    """Match Principled's normal-incidence F0 for the opaque dielectric lobe."""
    # A transmitting surface needs its actual IOR for refraction and medium
    # transitions. Its opaque fraction can only use the native unit weight.
    scale = max(0., 2. * level)
    if transmissive or scale == 1. or scale == 0.:
        return ior, min(1., scale)
    # Invert the dielectric F0 function so grazing reflection is preserved.
    # Avoid an infinite IOR when an artistic level pushes F0 up to one.
    root = min(1. - 1e-4, (ior - 1.) / (ior + 1.) * math.sqrt(scale))
    return (1. + root) / (1. - root), 1.


def sparse_lighting_available(settings):
    return (settings.filter.startswith("RR_RTXPT") and settings.samples == 1
            and settings.cache == "Off" and not getattr(settings, "sharc", False)
            and not getattr(settings, "nrc", False))


def roulette_available(settings):
    return settings.bounces >= 2


def columns(m):
    return list(sum((tuple(c) for c in m.col), ()))


def incoming(socket):
    return socket.links[0].from_node if socket.is_linked else None


def emission_controlled(inputs):
    """Emitter sidedness follows the wiring and animation, even on dark frames."""
    sockets = (inputs["Emission Color"], inputs["Emission Strength"])
    if any(socket.is_linked for socket in sockets):
        return True
    anim = sockets[0].id_data.original.animation_data
    if anim is None:
        return False
    paths = {socket.path_from_id("default_value") for socket in sockets}
    if any(curve.data_path in paths for curve in anim.drivers):
        return True
    from bpy_extras.anim_utils import action_get_channelbag_for_slot
    bag = action_get_channelbag_for_slot(anim.action, anim.action_slot)
    return bag is not None and any(curve.data_path in paths for curve in bag.fcurves)


def scalar_input(socket, obj, depth=0):
    """Read spatially constant values without evaluating a shader per vertex."""
    if not socket.is_linked:
        return socket.default_value
    source = socket.links[0].from_socket
    node = source.node
    if node.type == "VALUE":
        return source.default_value
    if node.type == "ATTRIBUTE" and node.attribute_type == "OBJECT" and source.type == "VALUE":
        value = obj.get(node.attribute_name, 0.)
        if isinstance(value, (int, float)):
            return float(value)
    if node.type == "MATH" and node.operation == "SUBTRACT" and depth < 4:
        a, b = (scalar_input(node.inputs[i], obj, depth + 1) for i in (0, 1))
        if a is not None and b is not None:
            return max(0., min(1., a - b)) if node.use_clamp else a - b
    return None


def image_pixels(image, *, srgb):
    """Read Blender storage once, converting RGB only when the destination needs it."""
    w, h = image.size
    pixels = np.empty((h, w, 4), "f")
    image.pixels.foreach_get(pixels.ravel())
    # Blender exposes sRGB bytes normalized to [0, 1] without decoding them.
    # Float buffers and non-color data already hold linear values.
    encoded = not image.is_float and image.colorspace_settings.name == "sRGB"
    if encoded != srgb:
        rgb = np.maximum(pixels[:, :, :3], 0)
        if srgb:
            rgb = np.minimum(rgb, 1)
            pixels[:, :, :3] = np.where(rgb < 0.0031308, 12.92 * rgb, 1.055 * rgb ** (1 / 2.4) - 0.055)
        else:
            pixels[:, :, :3] = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    return pixels


def surface_options(obj, inputs, base_texture):
    """Read thin-sheet scattering separately from the texture's silhouette."""
    options = {}
    wall = inputs.get("Thin Wall")
    if wall is not None and not wall.is_linked and wall.default_value:
        weight = scalar_input(inputs["Subsurface Weight"], obj)
        if weight is not None:
            options["thin_diffuse"] = max(0., min(1., weight))
    alpha = inputs["Alpha"]
    if base_texture is not None and alpha.is_linked:
        source = alpha.links[0].from_socket
        rounded = source.node.type == "MATH" and source.node.operation == "ROUND"
        if rounded:
            mask = source.node.inputs[0]
            if not mask.is_linked:
                return options
            source = mask.links[0].from_socket
        if source.node == base_texture and source.identifier == "Alpha":
            if rounded:
                options["alpha_cutoff"] = .5
            else:
                options["alpha_blend"] = True
    return options


def surface(tree, kind):
    for node in tree.nodes:
        if node.type == kind and node.is_active_output:
            return incoming(node.inputs["Surface"])
    return None


def optics(tree, result, obj, warnings):
    """Homogeneous Beer extinction, in inverse Blender units."""
    output = next((n for n in tree.nodes if n.type == "OUTPUT_MATERIAL" and n.is_active_output), None)
    volume = incoming(output.inputs["Volume"]) if output else None
    if volume is None:
        return
    if volume.type == "VOLUME_ABSORPTION" and not volume.inputs["Color"].is_linked:
        density = scalar_input(volume.inputs["Density"], obj)
        if density is not None:
            if density > 0:
                result["attenuation"] = [math.exp(-max(0., 1. - c)) for c in volume.inputs["Color"].default_value[:3]]
                result["distance"] = 1. / density
            return
    warnings.add(f"{obj.name}: unsupported volume shader or varying extinction")


def correspondence(mesh, tri, slots, loops, uv):
    """Fingerprint bind data in the exact order used by the triangle stream."""
    digest = hashlib.blake2b(digest_size=32)
    digest.update(np.asarray([len(mesh.vertices), len(loops), len(tri)], "<u8"))
    for data in (loops, tri, slots, uv):
        digest.update(data)
    # Geometry Nodes can supply persistent point IDs. Check those too,
    # including permutations that leave the connectivity unchanged.
    ids = mesh.attributes.get("id")
    if ids and ids.domain == "POINT" and ids.data_type == "INT":
        values = np.empty(len(mesh.vertices), "i")
        ids.data.foreach_get("value", values)
        digest.update(values)
    return digest.digest()


def uses_uv(mat):
    if not mat or not mat.node_tree:
        return False
    return any(n.type == "TEX_IMAGE" and n.image for n in mat.node_tree.nodes)


def indexed_corners(corners, loops, uv, smooth):
    """Share identical point attributes, preserving triangle order."""
    # Split normals belong to loops. On a smooth mesh only the corners
    # whose UV differs from their point's representative need a split.
    owners = corners
    if smooth:
        points = loops[corners]
        representative = np.empty(int(points.max()) + 1, dtype="i")
        representative[points] = corners
        ref = representative[points]
        match = (uv[corners].view("u4") == uv[ref].view("u4")).all(axis=1)
        owners = points if match.all() else np.where(match, ref, corners)
    # Hardware ray queries already return the triangle ID. Preserve
    # triangle order and winding without duplicating the first corner.
    lookup = np.full(int(owners.max()) + 1, -1, dtype="i")
    lookup[owners] = corners
    live = lookup >= 0
    gather = lookup[live]
    lookup[live] = np.arange(len(gather), dtype="i")
    return gather, lookup[owners].astype("<u4", copy=False)


def cluster_source(settings):
    if settings.ray_geometry == "RtxMegaGeometry":
        if settings.cluster_source == "Fixed":
            # Fixed uses consecutive corners, so an unindexed triangle may
            # cost three vertices. Never exceed either cap when emitting IDs.
            return ("Fixed", min(settings.cluster_triangles, settings.cluster_vertices // 3))
        if settings.cluster_source == "Mesh":
            return ("Mesh", settings.cluster_attribute)
    return ("Auto", None)


def face_clusters(mesh, name):
    attribute = mesh.attributes.get(name)
    if attribute is None:
        return None
    if attribute.domain != "FACE" or attribute.data_type != "INT":
        raise ValueError(f"{mesh.name}: {name} must be an integer face attribute")
    values = np.empty(len(mesh.polygons), dtype="i")
    attribute.data.foreach_get("value", values)
    if (values < 0).any():
        raise ValueError(f"{mesh.name}: {name} has negative cluster IDs")
    polygons = np.empty(len(mesh.loop_triangles), dtype="i")
    mesh.loop_triangles.foreach_get("polygon_index", polygons)
    return values[polygons].astype("<u4", copy=False)


# External Stream::allocate stores 256 vertices per row of a 16K-high
# texture. Bound the worst case (all three corners unique), before upload.
POSE_VERTEX_LIMIT = 256 * 16384


def pose_batches(selected, labels, fixed):
    """Split only at complete triangle/cluster boundaries. Use local indices."""
    limit = POSE_VERTEX_LIMIT // 3
    if len(selected) <= limit:
        yield selected
        return
    if fixed:
        limit -= limit % fixed
        if not limit:
            raise ValueError("Fixed cluster exceeds the pose stream capacity")
    if labels is None:
        for first in range(0, len(selected), limit):
            yield selected[first:first + limit]
        return
    # A custom cluster may be scattered throughout the material. Sort only
    # oversized streams and keep face and corner order inside every label.
    order = selected[np.argsort(labels[selected], kind="stable")]
    keys = labels[order]
    start = 0
    while start < len(order):
        end = min(start + limit, len(order))
        if end < len(order) and keys[end] == keys[end - 1]:
            end = int(np.searchsorted(keys, keys[end]))
        if end <= start:
            raise ValueError("Mesh cluster exceeds the pose stream capacity")
        yield order[start:end]
        start = end


def packed_layouts(selected, tri, loops, uv):
    """Pack adjacent Path batches by their indexed size, keeping face order."""
    gathers, parts = [], []
    vertices = entries = 0
    for faces in pose_batches(selected, None, None):
        corners = tri[faces].ravel()
        gather, idx = indexed_corners(corners, loops, uv, True)
        # In addition to the stream cap, keep triangle IDs exactly
        # representable in the ray scene's float metadata.
        if vertices + len(gather) > POSE_VERTEX_LIMIT or entries + len(idx) > 3 * (1 << 24):
            yield np.concatenate(gathers), np.concatenate(parts)
            gathers, parts = [], []
            vertices = entries = 0
        if vertices:
            idx += vertices
        parts.append(idx)
        gathers.append(gather)
        vertices += len(gather)
        entries += len(idx)
    if gathers:
        yield np.concatenate(gathers), np.concatenate(parts)


def triangles(obj, graph, mode, cache, groups, program=None):
    scene = graph.scene_eval
    source, option = groups
    layers = source == "Mesh" or program is not None
    mesh = obj.to_mesh(preserve_all_data_layers=True, depsgraph=graph) if layers else obj.to_mesh()
    try:
        mesh.calc_loop_triangles()
        labels = face_clusters(mesh, option) if source == "Mesh" else None
        tri = np.empty((len(mesh.loop_triangles), 3), "i")
        mesh.loop_triangles.foreach_get("loops", tri.ravel())
        slots = np.empty(len(tri), "i")
        mesh.loop_triangles.foreach_get("material_index", slots)
        loops = np.empty(len(mesh.loops), "i")
        mesh.loops.foreach_get("vertex_index", loops)
        xyz = np.empty((len(mesh.vertices), 3), "f")
        mesh.vertices.foreach_get("co", xyz.ravel())
        smooth = mesh.normals_domain == "POINT"
        normal_source = mesh.vertex_normals if smooth else mesh.corner_normals
        normals = np.empty((len(normal_source), 3), "f")
        normal_source.foreach_get("vector", normals.ravel())
        uv = np.zeros((len(loops), 2), "f")
        if program is not None and program.coordinates is not None:
            coords = np.asarray(program.coordinates(mesh, xyz), dtype="f")
            if coords.shape != (len(xyz), 2):
                raise ValueError("GPU pose coordinates must be UV pairs per bind point")
            uv[:] = coords[loops]
        elif mesh.uv_layers.active:
            mesh.uv_layers.active.data.foreach_get("uv", uv.ravel())
        if not all(np.isfinite(field).all() for field in (xyz, normals, uv)):
            raise ValueError(f"Non-finite mesh data in {obj.name}")
        bind = None
        if (program is not None or obj.is_deform_modified(scene, mode) or getattr(obj.original.data, "shape_keys", None)
                or any(m.type in {"OCEAN", "CLOTH", "MESH_SEQUENCE_CACHE", "SOFT_BODY"}
                       for m in obj.modifiers)):
            source_id = getattr(obj.original.data, "session_uid", None)
            bind = (source_id, correspondence(mesh, tri, slots, loops, uv), mesh.normals_domain,
                    program.key if program is not None else None)
        # Gather only the current packet. Creating every expanded corner
        # first would keep an additional full mesh alive during animation.
        def pack(corners):
            points = loops[corners]
            return np.column_stack((xyz[points], normals[points if smooth else corners],
                                    uv[corners])).astype("<f4", copy=False)

        fixed = option if source == "Fixed" else None
        for slot in np.unique(slots):
            slot = int(slot)
            selected = np.flatnonzero(slots == slot)
            if (bind is not None and labels is None and not fixed and smooth
                    and len(selected) > POSE_VERTEX_LIMIT // 3):
                # The bind digest includes corner order, material slots and UVs.
                # Subsequent poses reuse both the grouping and the index files.
                if ((bind, None, 0), slot) not in cache.layouts:
                    staged = {}
                    for part, (gather, indices) in enumerate(packed_layouts(selected, tri, loops, uv)):
                        layout = cache.allocate()
                        indices.tofile(cache.root / f"{layout}.idx")
                        staged[((bind, None, part), slot)] = (layout, gather, len(indices))
                    cache.layouts.update(staged)
                part = 0
                while ((bind, None, part), slot) in cache.layouts:
                    binding = (bind, None, part)
                    layout, gather, count = cache.layouts[binding, slot]
                    if program is not None:
                        program.output(slot, part, gather, loops[gather])
                    yield slot, part, pack(gather), binding, layout, count, None
                    part += 1
                continue
            batches = pose_batches(selected, labels, fixed) if bind is not None else (selected,)
            for part, faces in enumerate(batches):
                clusters = None
                if labels is not None:
                    clusters = cache.cluster_file(labels[faces])
                elif fixed:
                    clusters = cache.cluster_file(np.arange(len(faces), dtype="<u4") // fixed)
                if bind is None:
                    stream = pack(tri[faces].ravel())
                    yield slot, part, stream, None, None, len(stream), clusters
                    continue
                binding = (bind, clusters, part)
                key = (binding, slot)
                if key not in cache.layouts:
                    corners = tri[faces].ravel()
                    gather, indices = indexed_corners(corners, loops, uv, smooth)
                    layout = None
                    if len(gather) < len(corners):
                        layout = cache.allocate()
                        indices.tofile(cache.root / f"{layout}.idx")
                    else:
                        gather = corners
                    cache.layouts[key] = (layout, gather, len(corners))
                layout, gather, count = cache.layouts[key]
                if program is not None:
                    program.output(slot, part, gather, loops[gather])
                yield slot, part, pack(gather), binding, layout, count, clusters
        if program is not None:
            program.finish(mesh)
    finally:
        obj.to_mesh_clear()


def lamp(obj, matrix):
    data = obj.data
    rotation = matrix.to_quaternion()
    from mathutils import Vector
    direction = list(rotation @ Vector((0, 0, -1)))
    position = list(matrix.translation)
    rgb = [data.energy * c for c in data.color]
    if data.type == "SUN":
        return {"Directional": dict(direction=direction)}, rgb
    if data.type == "AREA":
        width = data.size * matrix.col[0].xyz.length
        height = (data.size_y if data.shape in {"RECTANGLE", "ELLIPSE"} else data.size) * matrix.col[1].xyz.length
        kind = {"Rectangle": dict(center=position,
                u=list(rotation @ Vector((width, 0, 0))),
                v=list(rotation @ Vector((0, -height, 0))))}
        return kind, [v / (math.pi * width * height) for v in rgb]
    if data.type == "SPOT":
        angle = min(math.pi / 2, data.spot_size / 2)
        kind = {"Spot": dict(position=position, direction=direction,
                           inner=angle * (1 - max(data.spot_blend, 0.0001)), outer=angle)}
    else:
        kind = {"Point": dict(position=position, radius=data.shadow_soft_size)}
    return kind, [v / (4 * math.pi) for v in rgb]


class SceneCache:
    lamp = staticmethod(lamp)

    def __init__(self, root):
        self.root = root
        self.counter = 0
        self.geometry = {}
        self.programs = {}
        self.identities = {}
        self.bindings = {}
        self.layouts = {}
        self.clusters = {}
        self.static_assets = {}
        self.shading = None
        self.textures = {}
        self.environment = None
        self.reset = True
        self.warnings = set()

    def allocate(self):
        self.counter += 1
        return self.counter

    def cluster_file(self, ids):
        ids = np.ascontiguousarray(ids, dtype="<u4")
        key = hashlib.blake2b(ids, digest_size=32).digest()
        if key not in self.clusters:
            token = self.allocate()
            ids.tofile(self.root / f"{token}.cls")
            self.clusters[key] = token
        return self.clusters[key]

    def invalidate(self, graph):
        dirty = set()
        for change in graph.updates:
            item = change.id.original
            if change.is_updated_geometry:
                dirty.add(item.session_uid)
            if item.id_type == "IMAGE":
                self.textures = {k:v for k,v in self.textures.items() if k[0] != item.session_uid}
                self.environment = None
                self.reset = True
        if dirty:
            self.geometry = {key: parts for key, parts in self.geometry.items()
                             if key in self.programs or dirty.isdisjoint(key)}

    def image_map(self, node, images, channel):
        image = node.image
        key = (image.session_uid, channel)
        if key not in self.textures:
            w, h = image.size
            values = image_pixels(image, srgb=channel == "color")
            if channel in ("rough", "transmission", "alpha_rough", "alpha_transmission"):
                # Socket conversion follows Blender linear RGB luminance. Leave
                # unrelated packed channels at unity so material factors survive.
                factor = (values[:,:,3].copy() if channel.startswith("alpha_") else
                          values[:,:,:3] @ np.array([.2126, .7152, .0722], "f"))
                values.fill(1.)
                values[:,:,int(channel.endswith("rough"))] = factor
            index = self.allocate()
            (values.clip(0, 1)*255).round().astype("u1").tofile(self.root / f"{index}.rgba")
            self.textures[key] = dict(id=index, size=[w,h])
        info = self.textures[key]
        if info not in images:
            images.append(info)
        return images.index(info)

    def maps(self, inputs, images, result):
        handles = [None]*3
        supported = set()
        for index, (name, field) in enumerate((("Roughness","rough"), ("Transmission Weight","transmission"))):
            socket = inputs.get(name)
            tex = incoming(socket) if socket else None
            if tex and tex.type == "TEX_IMAGE" and tex.image:
                prefix = "alpha_" if socket.links[0].from_socket.identifier == "Alpha" else ""
                handles[index] = self.image_map(tex,images,prefix+field)
                result[field] = 1.
                if field == "transmission":
                    result["glass"] = True
                supported.add(name)
        normal = incoming(inputs["Normal"])
        if normal and normal.type == "NORMAL_MAP" and normal.space == "TANGENT":
            tex = incoming(normal.inputs["Color"])
            strength = normal.inputs["Strength"]
            if tex and tex.type == "TEX_IMAGE" and tex.image and not strength.is_linked:
                handles[2] = self.image_map(tex,images,"normal")
                result["normal_scale"] = strength.default_value
                supported.add("Normal")
        if supported:
            result["data_maps"] = handles
        return supported

    def emission(self, color, strength, obj, images, result):
        """A linked color replaces the socket default. Strength is scene-linear."""
        supported = set()
        scale = scalar_input(strength, obj)
        if scale is not None:
            supported.add(strength.name)
        else:
            scale = strength.default_value
        tex = incoming(color)
        if (tex and tex.type == "TEX_IMAGE" and tex.image
                and color.links[0].from_socket.identifier == "Color"
                and tex.projection == "FLAT" and tex.extension == "REPEAT"
                and not tex.inputs["Vector"].is_linked):
            result["emission_texture"] = self.image_map(tex, images, "color")
            result["emission"] = [scale] * 3
            supported.add(color.name)
        else:
            result["emission"] = [x * scale for x in color.default_value[:3]]
        return supported

    def material(self, obj, mat, images):
        fallback = list(mat.diffuse_color[:3]) if mat else [0.8] * 3
        result = dict(color=fallback, metal=mat.metallic if mat else 0.,
                      rough=mat.roughness if mat else .5, spec=1., glass=False)
        if not mat or not mat.node_tree:
            return result, {}
        node = surface(mat.node_tree, "OUTPUT_MATERIAL")
        optics(mat.node_tree, result, obj, self.warnings)
        if node and node.type == "MIX_SHADER":
            a, b = (incoming(node.inputs[i]) for i in (1, 2))
            weight = scalar_input(node.inputs[0], obj)
            if weight is None:
                self.warnings.add(f"{mat.name}: spatial Mix Shader needs a provider, using first closure")
                node = a
            elif weight <= 0 or weight >= 1:
                node = a if weight <= 0 else b
            elif all(n and n.type in {"BSDF_PRINCIPLED", "BSDF_GLASS"} for n in (a,b)):
                first, opts = self.closure(obj, mat, a, images, result.copy())
                second, other = self.closure(obj, mat, b, images, result.copy())
                if opts or other or any(k in data for k in ("texture","emission_texture","data_maps") for data in (first,second)):
                    self.warnings.add(f"{mat.name}: textured Mix Shader requires a provider")
                    return first, opts
                self.warnings.add(f"{mat.name}: approximating Mix Shader with one weighted surface")
                for key in ("rough", "metal", "spec", "transmission", "alpha"):
                    first[key] += (second[key] - first[key]) * weight
                first["color"] = [x+(y-x)*weight for x,y in zip(first["color"], second["color"])]
                first["glass"] = first["transmission"] > 0
                if a.type != b.type:
                    first.pop("glass_bsdf", None)
                if second["glass"] and a.type != "BSDF_GLASS":
                    first["ior"] = second["ior"]
                    first.pop("abbe_number", None)
                    if "abbe_number" in second:
                        first["abbe_number"] = second["abbe_number"]
                return first, opts
        return self.closure(obj, mat, node, images, result)

    def closure(self, obj, mat, node, images, result):
        if node and node.type == "BSDF_GLASS":
            inputs = node.inputs
            # D91. An authored Glass BSDF gives the ratio across the
            # face. Keep ordinary Principled and older snapshots separate.
            result.update(color=list(inputs["Color"].default_value[:3]), glass=True, glass_bsdf=True,
                          transmission=1., alpha=1., metal=0., ior=max(1., inputs["IOR"].default_value),
                          rough=inputs["Roughness"].default_value)
            supported = self.maps(inputs, images, result)
            tex = incoming(inputs["Color"])
            if tex and tex.type == "TEX_IMAGE" and tex.image:
                result.update(texture=self.image_map(tex,images,"color"), color=[1.]*3)
                supported.add("Color")
            for socket in inputs:
                if socket.is_linked and socket.name not in supported:
                    self.warnings.add(f"{mat.name}: unsupported Glass link on {socket.name}")
            return result, {}
        if not node or node.type != "BSDF_PRINCIPLED":
            if node and node.type == "EMISSION":
                supported = self.emission(node.inputs["Color"], node.inputs["Strength"], obj, images, result)
                for socket in node.inputs:
                    if socket.is_linked and socket.name not in supported:
                        self.warnings.add(f"{mat.name}: unsupported Emission link on {socket.name}")
                result["color"] = [0.] * 3
                return result, {"emissive_surface": True}
            else:
                self.warnings.add(f"{mat.name}: using diffuse fallback")
            return result, {}
        inputs = node.inputs

        def val(key):
            return inputs[key].default_value

        tex = incoming(inputs["Base Color"])
        color = list(val("Base Color")[:3])
        if tex and tex.type == "TEX_IMAGE" and tex.image:
            result["texture"] = self.image_map(tex,images,"color")
            color = [1.] * 3
        options = surface_options(obj, inputs, tex if "texture" in result else None)
        transmission = scalar_input(inputs["Transmission Weight"], obj)
        if transmission is None:
            transmission = val("Transmission Weight")
        alpha = scalar_input(inputs["Alpha"], obj)
        alpha = 1. if alpha is None else min(1., max(0., alpha))
        if alpha < 1.:
            options["alpha_blend"] = True
        if inputs.get("Thin Wall") and val("Thin Wall") and transmission > 0:
            result["thickness"] = 0.
        supported = set()
        # D100. Blender 5.3 and OpenPBR parameterize inverse dispersion
        # as scale divided by Abbe number. Older nodes have neither input.
        scale = inputs.get("Transmission Dispersion Scale")
        number = inputs.get("Transmission Dispersion Abbe Number")
        if scale is not None and number is not None:
            fraction = scalar_input(scale, obj)
            abbe = scalar_input(number, obj)
            if fraction is not None and abbe is not None:
                supported.update((scale.name, number.name))
                if fraction > 0 and abbe > 0:
                    result["abbe_number"] = abbe / min(fraction, 1.)
        for key in ("Transmission Weight", "Alpha"):
            if scalar_input(inputs[key], obj) is not None:
                supported.add(key)
        if "texture" in result:
            supported.add("Base Color")
        if "thin_diffuse" in options:
            supported.add("Subsurface Weight")
        if "alpha_cutoff" in options or "alpha_blend" in options:
            supported.add("Alpha")
        if emission_controlled(inputs):
            options["emissive_surface"] = True
        supported.update(self.emission(inputs["Emission Color"], inputs["Emission Strength"], obj, images, result))
        level = scalar_input(inputs["Specular IOR Level"], obj)
        if level is None:
            level = val("Specular IOR Level")
        else:
            supported.add("Specular IOR Level")
        result.update(color=color, rough=val("Roughness"), metal=val("Metallic"),
                      glass=transmission > 0., transmission=min(1., max(0., transmission)), alpha=alpha,
                      ior=max(1., val("IOR")),
                      coat=val("Coat Weight"), coat_roughness=val("Coat Roughness"),
                      sheen=[val("Sheen Weight") * c for c in val("Sheen Tint")[:3]],
                      sheen_roughness=val("Sheen Roughness"))
        supported.update(self.maps(inputs, images, result))
        maps = result.get("data_maps", (None, None, None))
        result["ior"], result["spec"] = principled_reflection(
            result["ior"], level, result["glass"] or maps[1] is not None)
        for socket in inputs:
            if socket.is_linked and socket.name not in supported:
                self.warnings.add(f"{mat.name}: unsupported link on {socket.name}")
        return result, options

    def world(self, world):
        default = dict(sky=[0., 0., 0.], environment=None, yaw=0.)
        if not world:
            return default
        bg = surface(world.node_tree, "OUTPUT_WORLD") if world.node_tree else None
        if not bg or bg.type != "BACKGROUND":
            return dict(default, sky=list(world.color))
        strength = bg.inputs["Strength"].default_value
        color = bg.inputs["Color"]
        source = incoming(color)
        # A single environment drives both lighting and the visible sky.
        # For Light Path -> Is Camera Ray, the zero branch lights the scene.
        if (source and source.type == "MIX" and source.data_type == "RGBA"
                and source.blend_type == "MIX" and not source.mute):
            factor = source.inputs[0]
            control = incoming(factor)
            if (control and control.type == "LIGHT_PATH" and not control.mute
                    and factor.links[0].from_socket == control.outputs["Is Camera Ray"]):
                color = next(pin for pin in source.inputs if pin.enabled and pin.name == "A")
                source = incoming(color)
                self.warnings.add("World: using the lighting environment for the camera background")
        if not source:
            return dict(default, sky=[x * strength for x in color.default_value[:3]])
        if source.type == "VECT_MATH" and source.operation == "MAXIMUM":
            source = incoming(source.inputs[0])
        if not source or source.type != "TEX_ENVIRONMENT" or not source.image:
            raise ValueError("Expected Background with a constant or environment texture")
        image = source.image
        key = (image.session_uid, strength)
        if not self.environment or self.environment[0] != key:
            w, h = image.size
            pixels = image_pixels(image, srgb=False)
            (pixels[::-1, :, :3].clip(0) * strength).astype("<f4").tofile(self.root / "environment.f32")
            self.environment = key, dict(size=[w, h], id=self.allocate())
        mapping = incoming(source.inputs["Vector"])
        yaw = -mapping.inputs["Rotation"].default_value.z if mapping and mapping.type == "MAPPING" else 0.
        return dict(default, environment=self.environment[1], yaw=yaw)

    def export(self, graph, camera, size):
        scene = graph.scene_eval
        settings = scene.tileink
        groups = cluster_source(settings)
        objects, lights, images = [], [], []
        active = set()
        self.warnings.clear()
        identities, bindings, surfaces = {}, {}, {}
        streams, claimed = {}, set()
        producers, jobs = {}, {}
        appearances = {}
        surface_keys = {}
        mode = "RENDER" if graph.mode == "RENDER" else "PREVIEW"
        for instance in graph.object_instances:
            obj = instance.object
            if not instance.show_self:
                continue
            matrix = instance.matrix_world
            if obj.type == "LIGHT":
                lights.append(self.lamp(obj, matrix))
                continue
            if obj.type not in {"MESH", "CURVE", "FONT", "SURFACE"}:
                continue
            # Geometry Nodes can expose an empty host and several generated
            # meshes with the same original object. A simulation can also
            # replace its evaluated data between frames without an edit.
            owner = obj.original.session_uid
            # Re-evaluating subdivision can vary unused UVs in the final
            # bits. A newly textured slot must request its complete data.
            mapped = tuple(uses_uv(slot.material) for slot in obj.material_slots) if mode == "RENDER" else ()
            source = obj.data.session_uid
            request = None
            if poses.active():
                identity = (owner, source)
                if identity not in producers:
                    producers[identity] = poses.resolve(obj, graph)
                if producers[identity] is not None:
                    source, request = producers[identity]
            key = (owner, obj.data.original.session_uid, source, mapped, groups)
            active.add(key)
            if request is not None:
                jobs[key] = request
            if key not in self.geometry:
                parts = []
                program = poses.Program(self, request) if request is not None else None
                for slot, part, stream, bind, layout, count, clusters in triangles(obj, graph, mode, self, groups, program):
                    # A fresh render depsgraph can mark every static object
                    # dirty. Reuse only byte-identical exported attributes.
                    asset = None
                    if bind is None:
                        attributes = stream
                        if mode == "RENDER" and not (slot < len(mapped) and mapped[slot]):
                            attributes = np.ascontiguousarray(stream[:, :6])
                        content = (owner, slot, clusters, hashlib.blake2b(attributes, digest_size=32).digest())
                        asset = self.static_assets.get(content)
                    if asset is None:
                        asset = self.allocate()
                        stream.tofile(self.root / f"{asset}.bin")
                        if bind is None:
                            self.static_assets[content] = asset
                    parts.append((slot, part, asset, count, bind, layout, clusters))
                self.geometry[key] = parts
                if program is not None:
                    self.programs[key] = program
            bound = self.programs.get(key)
            if (bound and bound.last_step is not None and
                    request.step not in (bound.last_step, bound.last_step + 1)):
                self.reset = True
            for slot, part, token, count, bind, layout, clusters in self.geometry[key]:
                mat = obj.material_slots[slot].material if slot < len(obj.material_slots) else None
                # Evaluated IDs can all report session_uid == 0. Use original ID
                # owners and the actual evaluated material, scoped to this export.
                material_key = (owner, mat.as_pointer() if mat else None, slot, bound)
                if material_key not in appearances:
                    output = (next((n for n in mat.node_tree.nodes if n.type == "OUTPUT_MATERIAL" and n.is_active_output), None)
                              if mat and mat.node_tree else None)
                    if bound and slot in bound.surfaces:
                        appearances[material_key] = (bound.surfaces[slot], {})
                    elif output and not output.inputs["Surface"].is_linked and output.inputs["Volume"].is_linked:
                        self.warnings.add(f"{mat.name}: volume-only geometry omitted, no participating medium export")
                        appearances[material_key] = None
                    else:
                        appearances[material_key] = self.material(obj, mat, images)
                    guides = getattr(mat, "tileink_guides", None)
                    if guides and appearances[material_key] is not None:
                        props, opts = appearances[material_key]
                        guide = dict(dominant=guides.dominant, block_motion=guides.block_motion, exclude=guides.exclude)
                        props = dict(props, rtxpt=guide)
                        if guides.exclude_from_nee:
                            props["exclude_from_nee"] = True
                        appearances[material_key] = (props, opts)
                    if appearances[material_key] is not None:
                        props, _ = appearances[material_key]
                        # The renderer classifies light-only edits and checks
                        # the actual BSDF and atlas bindings. A reset here
                        # would discard RR before it sees that distinction.
                        if settings.filter.startswith("RR_RTXPT") and "emission" in props:
                            props = {k: v for k, v in props.items() if k != "emission"}
                        surface_keys[material_key] = props
                if appearances[material_key] is None:
                    continue
                # Keep motion identity independent of the evaluated mesh.
                identity = (owner, slot, part, tuple(instance.persistent_id),
                            instance.parent.original.session_uid if instance.parent else 0)
                identities[identity] = self.identities.get(identity) or self.allocate()
                # Only the evaluated buffer expires on a depsgraph update.
                # A stable instance may reuse its bind layout even when Blender
                # assigns fresh evaluated data IDs on every animation frame.
                previous = self.bindings.get(identity)
                pose = None
                if bind is not None:
                    if token not in streams:
                        prior = previous[1] if previous and previous[0] == bind else None
                        pose = prior if prior and prior not in claimed else self.allocate()
                        streams[token] = pose
                        claimed.add(pose)
                    pose = streams[token]
                bindings[identity] = (bind if pose else token, pose)
                if previous != bindings[identity]:
                    self.reset = True
                properties, options = appearances[material_key]
                if bound and slot in bound.materials:
                    options["gpu_material"] = [bound.key, bound.materials[slot]]
                surfaces[identity] = (surface_keys[material_key], options)
                objects.append(dict(id=identities[identity], geometry=token, pose=pose, topology=layout, clusters=clusters,
                                    material=dict(properties, count=count), model=columns(matrix),
                                    **options))
        if not objects:
            raise ValueError("Tileink requires at least one visible triangle")
        if len(self.identities) != len(identities):
            self.reset = True
        self.bindings = bindings
        self.identities = identities
        self.geometry = {key: value for key, value in self.geometry.items() if key in active}
        for orphan in self.programs.keys() - jobs.keys():
            self.programs.pop(orphan).remove(self.root)
        used = {(bind, slot) for parts in self.geometry.values() for slot, _, _, _, bind, _, _ in parts}
        for key in self.layouts.keys() - used:
            layout, _, _ = self.layouts.pop(key)
            if layout is not None:
                (self.root / f"{layout}.idx").unlink(missing_ok=True)
        active_labels = {o["clusters"] for o in objects}
        for key, token in list(self.clusters.items()):
            if token not in active_labels:
                (self.root / f"{token}.cls").unlink(missing_ok=True)
                del self.clusters[key]
        live = {token for parts in self.geometry.values() for _, _, token, *_ in parts}
        self.static_assets = {k: v for k, v in self.static_assets.items() if v in live}
        for path in self.root.glob("*.bin"):
            if path.stem.isdecimal() and int(path.stem) not in live:
                path.unlink()
        self.textures = {k: v for k, v in self.textures.items() if v in images}
        live_textures = {str(i["id"]) for i in images}
        for path in self.root.glob("*.rgba"):
            if path.stem.isdecimal() and path.stem not in live_textures:
                path.unlink()
        world = self.world(scene.world)
        # Render graphs report WORLD updates even on unchanged frames.
        # Compare the values actually delivered to the worker.
        lod_error = settings.lod_error_pixels if settings.lod_mode == "Continuous" else 0.0
        mega = {name: getattr(settings, name) for name in (
            "cluster_triangles", "cluster_vertices", "cluster_group_size", "node_width",
            "clas_pool_mib", "geometry_pool_mib",
        )}
        # Residency changes do not alter the sample sequence or invalidate RR.
        shading = (world, lights, surfaces, images, lod_error)
        if self.shading != shading:
            self.reset = True
        self.shading = shading
        result = dict(version=2, size=size, objects=objects, lights=lights, images=images,
                      samples=settings.samples, bounces=settings.bounces, reset=self.reset,
                      path_roulette=settings.path_roulette and roulette_available(settings),
                      roulette_threshold=settings.roulette_threshold,
                      trace_percent=int(settings.trace_percent) if sparse_lighting_available(settings) else 100,
                      mode="Path", ray_geometry=settings.ray_geometry, tlas_mode=settings.tlas_mode,
                      lod_mode=settings.lod_mode, lod_error_pixels=lod_error,
                      lod_cache_mib=settings.lod_cache_mib,
                      cache=settings.cache or "Off", filter=settings.filter or "Off",
                      **camera, **world, **mega)
        if jobs:
            result["gpu_poses"] = [
                self.programs[key].frame(request, [streams[part[2]] for part in self.geometry[key]])
                for key, request in jobs.items()
            ]
        if settings.cache == "Orca":
            result["orca_seed_percent"] = settings.orca_seed_percent
            result["orca_voxel_size"] = settings.orca_voxel_size
        if getattr(settings, "sharc", False):
            result["sharc"] = True
        if getattr(settings, "nrc", False):
            result["nrc"] = True
        self.reset = False
        return result
