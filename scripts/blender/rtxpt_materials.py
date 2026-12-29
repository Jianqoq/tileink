"""Import local RTXPT material overrides into a Tileink player package.

The mesh comes from Blender, textures come from the original BC7 mip chains.
Only numeric asset IDs and portable material data reach the native renderer.
"""
from array import array
import hashlib
import json
import math
from pathlib import Path
import struct
import sys


def _json(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def initial_light_states(model, prop):
    """Resolve model defaults and per-instance light controllers at time zero."""
    lamps = {light["name"]: light.copy() for light in model.get("lights", [])}
    for group in prop.get("modelsLightsOverrides", []):
        if group.get("modelInstanceName", "SimplePropOnlyModel") != "SimplePropOnlyModel":
            continue
        for override in group.get("lightOverrides", []):
            if override["name"] in lamps:
                lamps[override["name"]].update(override)
    active = all(c.get("animTimeStart", -math.inf) < 0 < c.get("animTimeStop", math.inf)
                 for c in prop.get("components", []) if "Lighting" in c.get("type", ""))
    result = {}
    for name, lamp in lamps.items():
        enabled = active and lamp.get("enabled", True)
        off, on = lamp.get("autoOffTime", 0.), lamp.get("autoOnTime", 0.)
        if off > 0 and on > 0:
            # The first part of the cycle ends at the off event.
            enabled &= lamp.get("autoOnOffTimeOffset", 0.) % (off + on) < off
        result[name] = enabled
    return result


def _blocks(path, folder):
    with path.open("rb") as src:
        header = src.read(148)
        if (len(header) != 148 or header[:4] != b"DDS " or header[84:88] != b"DX10"
                or struct.unpack_from("<4I", header, 128) not in ((98, 3, 0, 1), (99, 3, 0, 1))):
            raise ValueError(f"Expected one 2D BC7 texture in {path}")
        height, width = struct.unpack_from("<II", header, 12)
        levels = max(1, struct.unpack_from("<I", header, 28)[0])
        if not 1 <= min(width, height) <= max(width, height) <= 16384 or levels > max(width, height).bit_length():
            raise ValueError(f"Invalid BC7 dimensions in {path}")
        length = sum(((max(1, width >> i)+3)//4) * ((max(1, height >> i)+3)//4) * 16
                     for i in range(levels))
        if path.stat().st_size != 148 + length:
            raise ValueError(f"Incorrect BC7 mip chain length in {path}")
        data = src.read(length)
    # Stay within the exactly representable JSON integer range.
    ident = int.from_bytes(hashlib.sha256(header + data).digest()[:6], "little")
    dest = folder / f"{ident}.bc7"
    if dest.exists():
        if dest.read_bytes() != data:
            raise ValueError(f"Texture ID collision or truncated file at {dest}")
    else:
        with dest.open("xb") as output:
            output.write(data)
    return dict(id=ident, size=[width, height], bc7_levels=levels)


def package_files(folder, frame):
    """Select live buffers from a fresh, private export staging directory."""
    images = {str(image["id"]) for image in frame["images"] if not image.get("bc7_levels")}
    meshes = {str(obj["geometry"]) for obj in frame["objects"]}
    for path in folder.iterdir():
        if path.suffix == ".bin" and path.stem not in meshes:
            continue
        if path.suffix == ".rgba" and path.stem not in images:
            continue
        yield path


def _tracks(scene):
    tracks = {}
    for animation in scene.get("animations", []):
        for ch in animation["channels"]:
            if ch.get("attribute") != "emissiveIntensity" or not ch["target"].startswith("material:"):
                continue
            name = ch["target"][len("material:"):].casefold()
            keys = [(float(k["time"]), float(k["value"])) for k in ch["data"]]
            if (name in tracks or ch.get("mode") != "step" or len(keys) < 2 or keys[0][0] != 0
                    or any(not math.isfinite(t) or not math.isfinite(v) or v < 0 for t, v in keys)
                    or any(b[0] <= a[0] for a, b in zip(keys, keys[1:]))):
                raise ValueError(f"Expected a single increasing step track from time zero for {name}")
            tracks[name] = keys
    return tracks


def _source_uvs(folder, geometry):
    # Blender's glTF import changes v to 1-v. Restore it before computing
    # tangents. Flipping only the lookup leaves normal-map Y inverted.
    values = array("f")
    values.frombytes((folder / f"{geometry}.bin").read_bytes())
    if not values or len(values) % 24:
        raise ValueError("Expected a static triangle list with eight floats per vertex")
    if sys.byteorder != "little":
        values.byteswap()
    values[7::8] = array("f", (1. - v for v in values[7::8]))
    if sys.byteorder != "little":
        values.byteswap()
    ident = int.from_bytes(hashlib.sha256(values).digest()[:6], "little")
    dest = folder / f"{ident}.bin"
    if dest.exists():
        if dest.read_bytes() != values.tobytes():
            raise ValueError(f"Geometry ID collision at {dest}")
    else:
        with dest.open("xb") as output:
            values.tofile(output)
    return ident


def _closed(path):
    # Blender splits vertices along UV seams. Test directed edges by position
    # on the very triangles submitted to the renderer, after material splits.
    # Touching closed shells can use an edge more than once in each direction.
    # Balance multiplicities so face order cannot change the medium type.
    edges = {}
    has_faces = False
    vertices = struct.iter_unpack("<3f20x", path.read_bytes())
    for a, b, c in zip(vertices, vertices, vertices, strict=True):
        if a == b or b == c or c == a:
            continue
        has_faces = True
        for start, end in ((a, b), (b, c), (c, a)):
            edge, sign = ((start, end), 1) if start < end else ((end, start), -1)
            balance = edges.get(edge, 0) + sign
            if balance:
                edges[edge] = balance
            else:
                del edges[edge]
    return has_faces and not edges


def material_library(scene_file):
    """Share the same precedence for native export and Cycles references."""
    root = scene_file.parent
    files = {}
    for d in (root / "Materials", root / "Materials" / scene_file.stem):
        for path in d.glob("*.material.json"):
            files[path.name[:-len(".material.json")].casefold()] = path
    if not files:
        raise ValueError(f"No material library next to {scene_file}")
    return files


def import_scene(frame, folder, scene_file):
    """Resolve source names before sharing/deduplicating material rows."""
    scene_file = scene_file.resolve()
    root = scene_file.parent
    scene = _json(scene_file)
    tracks = _tracks(scene)
    files = material_library(scene_file)
    frame["emission_tracks"] = [dict(keys=keys) for keys in tracks.values()]
    index = {name: i for i, name in enumerate(tracks)}
    old = frame["images"]
    images, indices, materials = [], {}, {}

    def image(data, key):
        if not data.get(key) or not data.get("Enable" + key, True):
            return None
        source = (root / data[key]["path"].replace(chr(92), "/")).resolve()
        if not source.is_file():
            source = source.with_suffix(".dds").resolve()
        if not source.is_relative_to(root):
            raise ValueError(f"Texture outside the local asset tree: {source}")
        if source not in indices:
            indices[source] = len(images)
            images.append(_blocks(source, folder))
        return indices[source]

    def original(i):
        if i is not None and i not in indices:
            indices[i] = len(images)
            images.append(old[i])
        return indices.get(i)

    closed, geometry_ids = {}, {}
    visible = []
    missing = set()
    for obj in frame["objects"]:
        m = obj["material"] = obj["material"].copy()
        model, name = m.pop("source_material", ("", ""))
        label = (f"{model}.{name}" if model else name).casefold()
        if label not in files:
            missing.add(label)
            visible.append(obj)
            m["texture"] = original(m.get("texture"))
            m["emission_texture"] = original(m.get("emission_texture"))
            m["data_maps"] = [original(i) for i in m.get("data_maps", (None, None, None))]
            continue
        if label not in materials:
            materials[label] = _json(files[label])
        c = materials[label]
        if c.get("SkipRender", False):
            continue
        visible.append(obj)
        sg = c.get("UseSpecularGlossModel", False)
        if c.get("MetalnessInRedChannel"):
            raise ValueError(f"Unsupported red metalness channel in {label}")
        transmission = c.get("TransmissionFactor", 0.) if c.get("EnableTransmission", True) else 0.
        thin = c.get("ThinSurface", False)
        if transmission and not thin:
            geometry = obj["geometry"]
            if geometry not in closed:
                closed[geometry] = _closed(folder / f"{geometry}.bin")
            thin = not closed[geometry]
        distance = c.get("VolumeAttenuationDistance")
        attenuate = transmission > 0 and not thin and distance is not None and distance < 1e30
        if attenuate and not (distance > 0 and math.isfinite(distance)):
            raise ValueError(f"Invalid attenuation distance in {label}")
        track = index.get(name.casefold()) if c.get("UseDonutEmissiveIntensity") else None
        strength = c.get("EmissiveIntensity", 1.) if track is None else 1.
        if track is not None:
            obj["emission_track"] = track
        dominant = {-1: "Surface", 0: "Transmission", 1: "Reflection"}
        motion = {0: "Off", 1: "AutoLow", 2: "AutoHigh", 3: "Full"}
        guides = dict(dominant=dominant[c.get("PSDDominantDeltaLobe", -1)],
                      block_motion=motion[c.get("PSDBlockMotionVectorsAtSurfaceType", 0)],
                      exclude=c.get("PSDExclude", False))
        m.update(rtxpt=guides, texture_lod_bias=-1., color=c["BaseOrDiffuseColor"], texture=image(c, "BaseTexture"),
                 data_maps=[image(c, "OcclusionRoughnessMetallicTexture"),
                            image(c, "TransmissionTexture"), image(c, "NormalTexture")],
                 normal_scale=c.get("NormalTextureScale", 1.),
                 spec_gloss=c["SpecularColor"] if sg else None, spec=1.,
                 metal=0. if sg else c.get("Metalness", 0.), rough=c["Roughness"],
                 ior=c.get("IoR", 1.5), glass=transmission > 0, transmission=transmission,
                 thickness=float(transmission > 0 and not thin), open_interface=False,
                 attenuation=c.get("VolumeAttenuationColor") if attenuate else None,
                 distance=distance if attenuate else None,
                 emission=[x * strength for x in c.get("EmissiveColor", [0.]*3)],
                 emission_texture=image(c, "EmissiveTexture"),
                 front_emission_only=True, exclude_from_nee=c.get("ExcludeFromNEE", False))
        if m["texture"] is not None or m["emission_texture"] is not None or any(i is not None for i in m["data_maps"]):
            if obj.get("topology") is not None or obj.get("pose") is not None:
                raise ValueError("Source UV restoration requires static, unindexed triangles")
            key = obj["geometry"]
            if key not in geometry_ids:
                geometry_ids[key] = _source_uvs(folder, key)
            obj["geometry"] = geometry_ids[key]
        obj["thin_diffuse"] = c.get("DiffuseTransmissionFactor", 0.) if thin else None
        obj["alpha_cutoff"] = c.get("AlphaCutoff", .5) if c.get("EnableAlphaTesting") else None
        # Opaque and refractive surfaces do not use opacity as a cutout.
        obj["alpha_blend"] = False
        m["alpha"] = c.get("Opacity", 1.) if obj["alpha_cutoff"] is not None else 1.
    if not materials:
        raise ValueError("No matching source materials in the evaluated scene")
    frame["objects"] = visible
    frame["images"] = images
    print(f"Imported {len(materials)} materials and {len(tracks)} intensity tracks. "
          f"Retained Blender materials for {sorted(missing)}")
