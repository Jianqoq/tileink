"""One-time Cycles references for new cases in tests/transport_quality.rs."""
import argparse
import json
import math
from pathlib import Path
import sys

import bpy
import numpy as np
from mathutils import Matrix, Vector


def material(item, texture):
    kind, rgb, rough = item["kind"], item["rgb"], item["rough"]
    mat = bpy.data.materials.new(kind)
    if mat.node_tree is None:
        mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    nodes.clear()
    make = nodes.new

    def shader(name, color):
        node = make("ShaderNode" + name)
        node.inputs["Color"].default_value = (*color, 1)
        if "Roughness" in node.inputs:
            node.inputs["Roughness"].default_value = rough
        return node

    if kind == "mist":
        # Cycles uses an isotropic phase function for this homogeneous reference
        # used for this volume. See D65.
        volume = make("ShaderNodeVolumeScatter")
        volume.inputs["Color"].default_value = (.92, .92, .92, 1)
        volume.inputs["Density"].default_value = 1 / 5.5
        links.new(volume.outputs[0], make("ShaderNodeOutputMaterial").inputs["Volume"])
        return mat
    if kind == "leaf":
        bsdf = make("ShaderNodeMixShader")
        bsdf.inputs[0].default_value = .45
        links.new(shader("BsdfDiffuse", rgb).outputs[0], bsdf.inputs[1])
        links.new(shader("BsdfTranslucent", rgb).outputs[0], bsdf.inputs[2])
    elif kind == "mask":
        name = "Cutout"
        image = bpy.data.images.get(name)
        if image is None:
            image = bpy.data.images.new(name, 128, 128, alpha=True)
            image.colorspace_settings.name = "Non-Color"
            pixels = []
            for iy in range(128):
                for ix in range(128):
                    x, y = ix // 4, iy // 4
                    u, v = (x + .5) / 16 - 1, (y + .5) / 16 - 1
                    leaf = u*u*1.45 + v*v*1.08 < 1
                    gap = (x + 2*y) % 9 <= 2 and abs(x-16) > 1
                    pixels.extend((1., 1., 1., float(leaf and not gap)))
            image.pixels.foreach_set(pixels)
        texture = make("ShaderNodeTexImage")
        texture.image = image
        texture.interpolation = "Linear"
        texture.extension = "REPEAT"
        cutoff = make("ShaderNodeMath")
        cutoff.operation = "GREATER_THAN"
        cutoff.inputs[1].default_value = .5
        links.new(texture.outputs["Alpha"], cutoff.inputs[0])
        bsdf = make("ShaderNodeMixShader")
        links.new(cutoff.outputs[0], bsdf.inputs[0])
        links.new(shader("BsdfTransparent", (1, 1, 1)).outputs[0], bsdf.inputs[1])
        links.new(shader("BsdfDiffuse", tuple(c * 254/255 for c in rgb)).outputs[0],
                  bsdf.inputs[2])
    elif kind == "dielectric":
        bsdf = make("ShaderNodeBsdfPrincipled")
        bsdf.inputs["Base Color"].default_value = (*rgb, 1)
        bsdf.inputs["Roughness"].default_value = rough
    elif item.get("abbe") is not None:
        # D68. The projected caustic uses native spectral transmission.
        bsdf = make("ShaderNodeBsdfPrincipled")
        bsdf.inputs["Base Color"].default_value = (*rgb, 1)
        bsdf.inputs["Roughness"].default_value = rough
        bsdf.inputs["IOR"].default_value = 1.5
        bsdf.inputs["Transmission Weight"].default_value = 1.
        bsdf.inputs["Transmission Dispersion Scale"].default_value = 1.
        bsdf.inputs["Transmission Dispersion Abbe Number"].default_value = item["abbe"]
    elif item.get("dispersion", 0) > 0:
        # D67. Approximate spectral dispersion with three exclusive RGB
        # closures, each using its own IOR and a neutral incident spectrum.
        spread = item["dispersion"]
        lobes = []
        for band in range(3):
            glass = shader("BsdfGlass", tuple(float(band == i) for i in range(3)))
            glass.distribution = "GGX"
            glass.inputs["IOR"].default_value = 1.5 + spread * (band - 1)
            lobes.append(glass)
        bsdf = lobes[0]
        for glass in lobes[1:]:
            mix = make("ShaderNodeAddShader")
            links.new(bsdf.outputs[0], mix.inputs[0])
            links.new(glass.outputs[0], mix.inputs[1])
            bsdf = mix
    elif kind == "sheet":
        # Both interfaces of a parallel thin sheet. D59 in research-credits.md.
        # F + (1-F)^2 F/(1-F^2) = 2F/(1+F). Tint on transmission only.
        fresnel = make("ShaderNodeFresnel")
        # Both exterior media are air. Cycles internally inverts the socket
        # on a back hit, including a shadow ray from the paper (D61).
        index = make("ShaderNodeMath")
        index.operation = "MULTIPLY_ADD"
        links.new(make("ShaderNodeNewGeometry").outputs["Backfacing"], index.inputs[0])
        index.inputs[1].default_value = 1/1.5 - 1.5
        index.inputs[2].default_value = 1.5
        links.new(index.outputs[0], fresnel.inputs["IOR"])
        f = fresnel.outputs[0]

        def math_node(op, a, b):
            node = make("ShaderNodeMath")
            node.operation = op
            links.new(a, node.inputs[0])
            if isinstance(b, int):
                node.inputs[1].default_value = b
            else:
                links.new(b, node.inputs[1])
            return node.outputs[0]

        reflection = math_node("DIVIDE", math_node("MULTIPLY", f, 2), math_node("ADD", f, 1))
        bsdf = make("ShaderNodeMixShader")
        links.new(reflection, bsdf.inputs[0])
        links.new(shader("BsdfTransparent", rgb).outputs[0], bsdf.inputs[1])
        links.new(shader("BsdfAnisotropic", (1, 1, 1)).outputs[0], bsdf.inputs[2])
    else:
        bsdf = shader(dict(emit="Emission", matte="BsdfDiffuse", solid="BsdfGlass", water="BsdfGlass",
                           openglass="BsdfGlass",
                           absorb="BsdfGlass",
                           metal="BsdfAnisotropic")[kind], rgb)
        if kind in ("solid", "water", "absorb", "openglass", "metal"):
            bsdf.distribution = "GGX"
        if kind in ("solid", "water", "absorb", "openglass"):
            bsdf.inputs["IOR"].default_value = 1.333 if kind == "water" else 1.5
    if texture is not None:
        texture_kind = item["map"]["kind"]
        sample = make("ShaderNodeTexImage")
        sample.image = texture
        sample.interpolation = "Closest" if texture_kind == "base" else "Linear"
        sample.extension = "EXTEND"
        if texture_kind in ("base", "emissive"):
            # D69. Emissive RGB supplies both visible radiance and illumination.
            mul = make("ShaderNodeVectorMath")
            mul.operation = "MULTIPLY"
            mul.inputs[1].default_value = rgb
            links.new(sample.outputs["Color"], mul.inputs[0])
            target = "Base Color" if texture_kind == "base" and kind == "dielectric" else "Color"
            links.new(mul.outputs["Vector"], bsdf.inputs[target])
        else:
            normal = make("ShaderNodeNormalMap")
            links.new(sample.outputs["Color"], normal.inputs["Color"])
            links.new(normal.outputs["Normal"], bsdf.inputs["Normal"])
    output = make("ShaderNodeOutputMaterial")
    links.new(bsdf.outputs[0], output.inputs["Surface"])
    if kind == "absorb":
        bsdf.inputs["IOR"].default_value = 1.
        # D67. Translate one-metre transmittance to extinction per metre.
        coefficient = [-math.log(c) for c in (.18, .65, .88)]
        density = max(coefficient)
        absorption = make("ShaderNodeVolumeAbsorption")
        absorption.inputs["Density"].default_value = density
        absorption.inputs["Color"].default_value = (*[1 - c / density for c in coefficient], 1)
        links.new(absorption.outputs[0], output.inputs["Volume"])
    return mat


def populate(scene, data):
    def place(obj_data):
        obj = bpy.data.objects.new(obj_data.name, obj_data)
        scene.collection.objects.link(obj)
        return obj

    world = scene.world = bpy.data.worlds.new("World")
    if world.node_tree is None:
        world.use_nodes = True
    world.node_tree.nodes.get("Background").inputs["Color"].default_value = (*data["sky"], 1)
    hdr = data.get("hdr")
    if hdr:
        # D71. Tileink's +Y-up, +X-to-+Z longitude becomes Blender's +Z-up map.
        w, h = hdr["size"]
        x, y = hdr["origin"]
        dx, dy = hdr["extent"]
        pixels = np.ones((h, w, 4), dtype=np.float32)
        pixels[:, :, :3] = data["sky"]
        pixels[y:y + dy, x:x + dx, :3] = hdr["radiance"]
        image = bpy.data.images.new("HDR panorama", w, h, alpha=True, float_buffer=True)
        image.colorspace_settings.name = "Non-Color"
        image.pixels.foreach_set(pixels[::-1].ravel())
        nodes, links = world.node_tree.nodes, world.node_tree.links
        sky = nodes.new("ShaderNodeTexEnvironment")
        sky.image = image
        sky.interpolation = "Closest"
        sky.projection = "EQUIRECTANGULAR"
        axes = nodes.new("ShaderNodeSeparateXYZ")
        links.new(nodes.new("ShaderNodeTexCoord").outputs["Object"], axes.inputs[0])
        negate = nodes.new("ShaderNodeMath")
        negate.operation = "MULTIPLY"
        negate.inputs[1].default_value = -1
        links.new(axes.outputs["X"], negate.inputs[0])
        direction = nodes.new("ShaderNodeCombineXYZ")
        links.new(negate.outputs[0], direction.inputs["X"])
        links.new(axes.outputs["Z"], direction.inputs["Y"])
        links.new(axes.outputs["Y"], direction.inputs["Z"])
        links.new(direction.outputs[0], sky.inputs["Vector"])
        links.new(sky.outputs["Color"], nodes.get("Background").inputs["Color"])
    if data.get("scenery"):
        nodes = world.node_tree.nodes
        sky = nodes.new("ShaderNodeTexSky")
        # A visible solar disc disables the Vector socket in 5.3.1 (D96).
        # Use the same physical sky as the original references.
        sky.sky_type = "MULTIPLE_SCATTERING"
        earth = data["scenery"]
        x, y, z = earth["sun"]
        sky.sun_elevation = math.atan2(y, math.hypot(x, z))
        sky.sun_rotation = math.atan2(x, -z)
        sky.aerosol_density = earth["aerosols"]
        world.node_tree.links.new(sky.outputs[0], nodes.get("Background").inputs["Color"])
    camera = bpy.data.cameras.new("Camera")
    camera.sensor_fit = "VERTICAL"
    camera.lens = camera.sensor_height / (2 * math.tan(data["fov"]/2))
    camera.clip_start = .02 if data.get("travel") else .1
    scene.camera = place(camera)
    step = data.get("capture_step")
    phase = step / 6 if step is not None else 1
    eye = Vector(data.get("eye", (0, 0, 5)))
    scene.camera.location = eye + phase * Vector((data["shift"], 0, data.get("travel", 0)))
    scene.camera.rotation_euler = (data.get("pitch", 0), data.get("yaw", 0), 0)
    textures = {}
    for item in data["objects"]:
        mesh = bpy.data.meshes.new(item["kind"])
        vertices, ids = item["vertices"], item["indices"]
        positions = [v[:3] for v in vertices]
        normals = [v[3:] for v in vertices]
        if skin := item.get("skin"):
            # D72. Independently evaluate the same two joint transforms at this pose.
            pivot = Vector(skin["pivot"])
            turn = Matrix.Rotation(skin["angle"] * phase, 3, "Z")
            for i, weight in enumerate(skin["joint_weights"]):
                point, normal = Vector(positions[i]), Vector(normals[i])
                positions[i] = point.lerp(pivot + turn @ (point - pivot), weight)
                normals[i] = normal.lerp(turn @ normal, weight).normalized()
        mesh.from_pydata(positions, [], list(zip(*[iter(ids)]*3)))
        mesh.update()
        mesh.shade_smooth()
        mesh.normals_split_custom_set_from_vertices(normals)
        mapping = item.get("map")
        if item["kind"] == "mask" or mapping is not None:
            uv = mesh.uv_layers.new()
            for loop in mesh.loops:
                uv.data[loop.index].uv = item["texcoords"][loop.vertex_index]
        texture = None
        if mapping is not None:
            index, kind = mapping["image"], mapping["kind"]
            key = (index, kind)
            if key not in textures:
                source = data["textures"][index]
                texture = bpy.data.images.new(f"{kind}-{index}", *source["size"], alpha=True,
                                              float_buffer=True)
                texture.colorspace_settings.name = "Non-Color"
                pixels = np.asarray(source["rgba"], dtype=np.float32) / 255
                if kind in ("base", "emissive"):
                    rgb = pixels[:, :3]
                    # D62 and D69. Decode colors, not normal vectors.
                    rgb[:] = np.where(rgb <= .04045, rgb / 12.92,
                                      ((rgb + .055) / 1.055) ** 2.4)
                texture.pixels.foreach_set(pixels.ravel())
                textures[key] = texture
            texture = textures[key]
        mesh.materials.append(material(item, texture))
        place(mesh).location = Vector(item.get("motion", (0,0,0))) * phase
    for lamp in data["lights"]:
        light = bpy.data.lights.new("Light", lamp["kind"].upper())
        power = max(lamp["rgb"])
        light.color = [c/power for c in lamp["rgb"]]
        obj = place(light)
        if lamp["kind"] in ("point", "spot"):
            obj.location = lamp["vector"]
            light.shadow_soft_size = 0
            light.energy = 4 * math.pi * power  # PBRT 4e, Point Lights
            if lamp["kind"] == "spot":
                obj.rotation_euler = Vector(lamp["axis"]).to_track_quat("-Z", "Y").to_euler()
                light.spot_size = .48
                light.spot_blend = (math.cos(.16) - math.cos(.24)) / (1 - math.cos(.24))
        else:
            obj.rotation_euler = Vector(lamp["vector"]).to_track_quat("-Z", "Y").to_euler()
            light.angle = 0.
            light.energy = power

    if data.get("scenery") and not data["scenery"]["z_up"]:
        # Rotate the world geometry and camera together so Y is zenith.
        bpy.context.view_layer.update()
        rotation = Matrix.Rotation(math.pi / 2, 4, "X")
        for obj in scene.objects:
            obj.matrix_world = rotation @ obj.matrix_world


def bake(source):
    size, scenes = json.loads(source.read_bytes())
    root = source.parent
    # A factory reset also clears Cycles' device selection.
    bpy.ops.wm.read_factory_settings(use_empty=True)
    prefs = bpy.context.preferences.addons["cycles"].preferences
    prefs.compute_device_type = "OPTIX"
    prefs.refresh_devices()
    for device in prefs.devices:
        device.use = device.type == "OPTIX"
    devices = [d.name for d in prefs.devices if d.use]
    if not devices:
        raise RuntimeError("OptiX required for the reference bake")
    for case in scenes:
        scene = bpy.context.scene
        bpy.data.batch_remove(list(scene.objects))
        bpy.data.orphans_purge(do_recursive=True)
        render, cycles = scene.render, scene.cycles
        render.engine = "CYCLES"
        render.resolution_x, render.resolution_y = size
        render.resolution_percentage = 100
        render.use_motion_blur = render.use_compositing = False
        cycles.device = "GPU"
        # Fixed sample count and final-render OIDN controls (D61).
        cycles.samples = 8192
        cycles.seed = 17
        cycles.use_adaptive_sampling = False
        cycles.use_denoising = True
        cycles.denoiser = "OPENIMAGEDENOISE"
        cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
        cycles.denoising_prefilter = "ACCURATE"
        cycles.denoising_quality = "HIGH"
        cycles.pixel_filter_type = "BOX"
        cycles.max_bounces = cycles.diffuse_bounces = cycles.glossy_bounces = 6
        cycles.transmission_bounces = cycles.transparent_max_bounces = 6
        cycles.volume_bounces = 6
        cycles.blur_glossy = cycles.sample_clamp_direct = cycles.sample_clamp_indirect = 0.
        cycles.caustics_refractive = True
        populate(scene, case)
        if prefs.compute_device_type != "OPTIX" or not any(d.use for d in prefs.devices):
            raise RuntimeError("Cycles device was reset")
        fmt = render.image_settings
        fmt.file_format, fmt.color_mode = "OPEN_EXR", "RGB"
        fmt.color_depth, fmt.exr_codec = "32", "ZIP"
        out = root / (case["name"] + ".exr")
        print("Reference", case["name"], devices, cycles.samples, "SPP",
              cycles.denoiser, cycles.denoising_input_passes, flush=True)
        render.filepath = str(out)
        if bpy.ops.render.render(write_still=True) != {"FINISHED"}:
            raise RuntimeError(out)
        image = bpy.data.images.load(str(out), check_existing=False)
        pixels = np.empty(tuple(size[::-1])+(4,), dtype=np.float32)
        image.pixels.foreach_get(pixels.ravel())
        rgb = pixels[::-1, :, :3].astype("<f4").tobytes()
        (root / (case["name"]+".rgb")).write_bytes(rgb)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    bake(parser.parse_args(sys.argv[sys.argv.index("--")+1:]).source.resolve())
