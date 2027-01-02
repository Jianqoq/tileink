"""Restore the glass properties in a Lumenfold terrain capture loaded by Falcor."""

import argparse
import json
import struct
import zlib
from pathlib import Path


def glass_material(material):
    row = material["material"]
    # Lumenfold terrain uses five material types per emission tier. Glass is
    # the third type. Water and actor materials have their own transport rules.
    return 0 <= row < 85 and row % 5 == 2 and material["trans"] > 0 and material["cut"] < 0


def dye_texture(asset_dir, tint):
    return asset_dir / f"lumenfold-glass-{tint:06x}.png"


def linear(value):
    encoded = value / 255.0
    return encoded / 12.92 if encoded <= 0.04045 else ((encoded + 0.055) / 1.055) ** 2.4


def encode(value):
    srgb = 12.92 * value if value <= 0.0031308 else 1.055 * value ** (1 / 2.4) - 0.055
    return round(255 * srgb)


def dye_lookup(tint):
    colors = [linear(value) * linear(tint) for value in range(256)]
    # Lumenfold applies coverage to each interface's dye. Falcor square-roots
    # the texture at each face of a solid, so encode the squared per-face dye.
    return bytes(
        encode((1 - (alpha / 255) * (1 - color)) ** 2)
        for alpha in range(256)
        for color in colors
    )


def png_chunk(name, data):
    return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))


def bake_dye_atlas(capture_dir, asset_dir):
    materials = json.loads((asset_dir / "import.json").read_text(encoding="utf-8"))["materials"]
    tints = sorted({material["tint"] for material in materials if glass_material(material)})
    if not tints:
        return
    meta = json.loads((capture_dir / "capture.json").read_text(encoding="utf-8"))
    width, height = meta["texture"]
    pixels = (capture_dir / "atlas.rgba").read_bytes()
    if len(pixels) != width * height * 4:
        raise ValueError("Lumenfold atlas dimensions do not match the capture")
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    for tint in tints:
        red, green, blue = (dye_lookup((tint >> shift) & 255) for shift in (16, 8, 0))
        compress = zlib.compressobj()
        chunks = []
        for start in range(0, len(pixels), width * 4):
            row = pixels[start : start + width * 4]
            rgb = bytearray(1 + 3 * width)
            alpha = [value << 8 for value in row[3::4]]
            rgb[1::3] = bytes(red[a + c] for a, c in zip(alpha, row[0::4]))
            rgb[2::3] = bytes(green[a + c] for a, c in zip(alpha, row[1::4]))
            rgb[3::3] = bytes(blue[a + c] for a, c in zip(alpha, row[2::4]))
            chunks.append(compress.compress(rgb))
        chunks.append(compress.flush())
        dye_texture(asset_dir, tint).write_bytes(
            b"\x89PNG\r\n\x1a\n"
            + png_chunk(b"IHDR", header)
            + png_chunk(b"IDAT", b"".join(chunks))
            + png_chunk(b"IEND", b"")
        )


def restore_materials(scene, materials, asset_dir):
    from falcor import AlphaMode, MaterialTextureSlot

    source_by_name = {material["name"]: material for material in materials}
    matched = set()
    glass_count = 0
    for index in range(scene.stats["materialCount"]):
        material = scene.get_material(index)
        source = source_by_name.get(material.name)
        if source is None:
            continue
        material.emissiveFactor = source["emit"]
        if source["trans"] > 0:
            if abs(material.roughness - source["rough"]) >= 0.0005:
                raise ValueError(f"Unexpected roughness for {material.name}")
            continuous_glass = glass_material(source)
            material.specularTransmission = source["trans"]
            material.indexOfRefraction = source["ior"]
            material.thinSurface = not continuous_glass
            if continuous_glass:
                material.alphaThreshold = 0.0
                material.alphaMode = AlphaMode.Opaque
                texture = dye_texture(asset_dir, source["tint"])
                if not material.load_texture(MaterialTextureSlot.Transmission, str(texture), True):
                    raise RuntimeError(f"Could not load glass dye atlas {texture}")
                if material.alphaMode != AlphaMode.Opaque:
                    raise RuntimeError(f"Glass still uses alpha testing for {material.name}")
                glass_count += 1
        if source["cut"] >= 0:
            material.alphaThreshold = source["cut"]
        matched.add(material.name)
    if matched != source_by_name.keys():
        raise ValueError(f"Falcor did not import {sorted(source_by_name.keys() - matched)}")
    return len(matched), glass_count


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Bake Falcor transmission atlases from Lumenfold dye and coverage")
    parser.add_argument("capture", type=Path)
    parser.add_argument("asset", type=Path)
    args = parser.parse_args()
    bake_dye_atlas(args.capture, args.asset)
