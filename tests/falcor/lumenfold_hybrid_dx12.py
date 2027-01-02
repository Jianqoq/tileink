"""Offscreen, fixed-settings Lumenfold comparison on the local Falcor hybrid pass."""

import json
import math
import os
import sys
from pathlib import Path

from falcor import (
    RenderGraph,
    SceneBuilderFlags,
    SceneRenderSettings,
    createPass,
    float3,
)

# Mogwai executes the script from a string, without a script __file__.
sys.path.insert(0, os.environ["TILEINK_FALCOR_TOOLS"])
from lumenfold_glass import restore_materials


def run():
    asset = Path(os.environ["TILEINK_TOWN_GLTF"]).resolve()
    output = Path(os.environ["TILEINK_TOWN_OUT"]).resolve()
    info = json.loads((asset / "import.json").read_text(encoding="utf-8"))
    width, height = info["size"]
    m.resizeFrameBuffer(width, height)
    m.loadScene(str(asset / "town.gltf"), SceneBuilderFlags.DontMergeMaterials)
    scene = m.scene
    scene.animated = False
    count, glass_count = restore_materials(scene, info["materials"], asset)
    if scene.stats["instancedTriangleCount"] != info["counts"]["triangles"]:
        raise RuntimeError("Imported triangle count differs from the capture")

    has_sky = max(info["sky"]) > 0
    if has_sky:
        scene.setEnvMap(str(asset / "sky.hdr"))
    scene.renderSettings = SceneRenderSettings(
        useEnvLight=has_sky, useAnalyticLights=bool(len(scene.lights)),
        useEmissiveLights=True, useGridVolumes=False,
    )
    camera = scene.camera
    pose = info["camera"]
    camera.position = float3(*pose["pos"])
    camera.target = float3(*(xyz + offset for xyz, offset in zip(pose["pos"], pose["forward"])))
    camera.up = float3(*pose["up"])
    camera.aspectRatio = width / height
    camera.focalLength = camera.frameHeight / (2 * math.tan(info["vertical_fov"] / 2))
    camera.apertureRadius = 0.0
    camera.nearPlane = 0.05
    camera.farPlane = 4096.0

    graph = RenderGraph("Lumenfold DX12 hybrid benchmark")
    graph.addPass(createPass("VBufferRT", dict(samplePattern="Center", sampleCount=1, useAlphaTest=True)), "Primary")
    options = dict(
        mode="SpatiotemporalResampling", localLightCandidateCount=4, infiniteLightCandidateCount=1,
        envLightCandidateCount=1, brdfCandidateCount=0, maxHistoryLength=8, spatialSampleCount=4,
        samplingRadius=12.0, biasCorrection="Basic", useEmissiveTextures=True,
    )
    graph.addPass(createPass("RTXDIPass", dict(options=options)), "Hybrid")
    graph.addPass(createPass("ToneMapper", dict(autoExposure=False, exposureCompensation=0.0)), "Display")
    for channel in ("vbuffer", "mvec"):
        graph.addEdge("Primary." + channel, "Hybrid." + channel)
    graph.addEdge("Hybrid.color", "Display.src")
    graph.markOutput("Display.dst")
    graph.markOutput("Hybrid.color")
    m.addGraph(graph)
    m.setActiveGraph(graph)
    m.ui = False
    if graph.getPass("Hybrid").properties["options"]["localLightCandidateCount"] != 4:
        raise RuntimeError("Expected the local Falcor RTXDI hybrid pass")

    for _ in range(60):
        m.renderFrame()
    m.profiler.enabled = True
    for _ in range(12):
        m.renderFrame()
    m.profiler.start_capture(121)
    for _ in range(121):
        m.renderFrame()
    data = m.profiler.end_capture()
    m.profiler.enabled = False

    m.frameCapture.outputDir = str(output)
    m.frameCapture.baseFilename = "town"
    m.frameCapture.capture()
    report = dict(profiler=data, scene=dict(scene.stats), glass_materials=glass_count, materials_restored=count)
    (output / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    m.clock.exitFrame = m.clock.frame + 1


run()
