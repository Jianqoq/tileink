"""Build Tidewatch with the original, checksum-pinned Poly Haven meshes and 4K maps."""
from hashlib import sha256
import json
from math import cos, sin
from pathlib import Path
from shutil import copyfileobj
from urllib.request import Request, urlopen

HERE = Path(__file__).resolve().parent
OUT = HERE.parents[1] / "target" / "tide"
CDN = "https://dl.polyhaven.org/file/ph-assets/Models/"


def digest(file):
    h = sha256()
    with file.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def download():
    for line in (HERE / "assets.sha256").read_text().splitlines():
        expected, name, path = line.split()
        file = OUT / name
        if file.is_file() and digest(file) == expected:
            continue
        file.parent.mkdir(parents=True, exist_ok=True)
        temp = file.with_suffix(file.suffix + ".part")
        print(f"Fetching {name}", flush=True)
        request = Request(CDN + path, headers={"User-Agent": "TileinkStudio/1.0 (Tidewatch)"})
        with urlopen(request, timeout=90) as response, temp.open("wb") as out:
            copyfileobj(response, out)
        if digest(temp) != expected:
            raise ValueError(f"Unexpected asset version for {name}")
        temp.replace(file)


def mount(scene, name, location, yaw, scale):
    """These three static exports have no skins, animations or nested nodes."""
    data = json.loads((OUT / name / f"{name}_4k.gltf").read_text())
    first = {k: len(scene.setdefault(k, [])) for k in data if isinstance(data[k], list) and k != "scenes"}
    for kind in ("buffers", "images"):
        for item in data[kind]:
            item["uri"] = name + "/" + item["uri"]
    for view in data["bufferViews"]:
        view["buffer"] += first["buffers"]
    for a in data["accessors"]:
        a["bufferView"] += first["bufferViews"]
    for tex in data["textures"]:
        tex["source"] += first["images"]
        tex["sampler"] += first["samplers"]
    for m in data["materials"]:
        pbr = m["pbrMetallicRoughness"]
        for tex in (m["normalTexture"], pbr["baseColorTexture"], pbr["metallicRoughnessTexture"]):
            tex["index"] += first["textures"]
        # The exported packed ARM map carries occlusion in R.
        m["occlusionTexture"] = dict(pbr["metallicRoughnessTexture"], strength=0.8)
    for mesh in data["meshes"]:
        for p in mesh["primitives"]:
            p["material"] += first["materials"]
            p["indices"] += first["accessors"]
            for key in p["attributes"]:
                p["attributes"][key] += first["accessors"]
    for node in data["nodes"]:
        node["mesh"] += first["meshes"]
        node["translation"] = location
        node["rotation"] = [0, sin(yaw / 2), 0, cos(yaw / 2)]
        node["scale"] = scale
    for key in first:
        scene[key].extend(data[key])


def build():
    download()
    scene = {"asset": {"version": "2.0", "generator": "Tileink Tidewatch",
                       "copyright": "Poly Haven ship and shore assets (CC0), see README.md"}}
    mount(scene, "ship_pinnace", [0,0,0], 0, [1,1,1])
    mount(scene, "coastal_cliff_04", [-51,-4,12], 1.32, [1.55,1.92,1.55])
    mount(scene, "coast_rocks_01", [24,-0.32,-18], -0.26, [0.63,1.34,0.56])
    scene.update(scene=0, scenes=[dict(name="Tidewatch",nodes=list(range(len(scene["nodes"]))))])
    (OUT / "Tidewatch.gltf").write_text(json.dumps(scene,indent=2)+"\n")
    print(OUT / "Tidewatch.gltf")


if __name__ == "__main__":
    build()
