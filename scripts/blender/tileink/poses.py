"""Trusted add-on hooks for fixed-topology GPU deformation.

A provider owns its bind revision. It must change if the source point order,
topology, UVs, shader, static input tables or output layout changes. Never
source shader text or file paths from an untrusted .blend or custom property.
"""
from dataclasses import dataclass
import json
import math
from typing import Callable, Hashable

import numpy as np


@dataclass(frozen=True)
class GpuPose:
    """A fixed-topology GPU pose. Opt into automatic bind-mesh reduction
    only when lod_scale bounds the growth of local errors through the
    animation. A rigid translation, for example, has a scale of one.
    """
    revision: Hashable
    parameters: tuple
    bounds: tuple
    build: Callable
    lod_scale: float | None = None
    step: int | None = None
    coordinates: Callable | None = None


@dataclass(frozen=True)
class Output:
    """One packet in render vertex order. Indices refer to the bind mesh."""
    slot: int
    part: int
    target: int
    corners: np.ndarray
    points: np.ndarray

    @property
    def rows(self):
        return (len(self.points) + 255) // 256


_providers = {}


def register_pose_provider(provider):
    """Register a trusted (evaluated object, depsgraph) -> GpuPose or None function."""
    if not callable(provider) or provider in _providers:
        raise ValueError("Expected a new GPU pose provider")
    _providers[provider] = object()
    return provider


def unregister_pose_provider(provider):
    """Stop using this provider on the next scene export."""
    del _providers[provider]


def active():
    return bool(_providers)


def resolve(obj, graph):
    match = None
    for provider, token in _providers.items():
        request = provider(obj, graph)
        if request is None:
            continue
        if match is not None:
            raise ValueError(f"Multiple GPU pose providers claimed {obj.name}")
        if not isinstance(request, GpuPose) or not callable(request.build):
            raise TypeError("A pose provider must return GpuPose or None")
        scale = request.lod_scale
        if scale is not None and not (1 <= scale <= np.finfo(np.float32).max):
            raise ValueError("GPU pose lod_scale must be finite and at least one")
        match = ((token, request.revision, scale), request)
    return match


class Program:
    """Build a local compute pipeline once. Uniforms and bounds travel each frame."""
    uniform = 0

    def __init__(self, cache, pose):
        self._cache = cache
        self._pose = pose
        self._arrays = []
        self._passes = []
        self._feedback = []
        self._maps = {}
        self.materials = {}
        self.surfaces = {}
        self.coordinates = pose.coordinates
        self.last_step = None
        self.outputs = []
        self.key = cache.allocate()
        self.words = len(pose.parameters)

    def output(self, slot, part, corners, points):
        self.outputs.append(Output(slot, part, 1 + len(self.outputs), corners, points))

    def _array(self, width, height, data=None):
        if not (1 <= width <= 16384 and 1 <= height <= 16384):
            raise ValueError("Invalid GPU pose texture dimensions")
        self._arrays.append((width, height, data))
        return len(self.outputs) + len(self._arrays)

    def table(self, values):
        """Upload a height × width × 4 float32 image when binding this program."""
        data = np.asarray(values, dtype="<f4", order="C")
        if data.ndim != 3 or data.shape[2] != 4 or not np.isfinite(data).all():
            raise ValueError("Expected finite RGBA32F GPU pose data")
        token = self._cache.allocate()
        handle = self._array(data.shape[1], data.shape[0], token)
        data.tofile(self._cache.root / f"{token}.table")
        return handle

    def scratch(self, width, height):
        """Allocate a transient RGBA32F image shared across passes."""
        return self._array(width, height)

    def state(self, initial):
        """Return (read, write) handles. Swap them only after a submitted step."""
        if self._pose.step is None:
            raise ValueError("Persistent state needs an integer step")
        front = self.table(initial)
        back = self._array(*self._arrays[-1])
        self._feedback.append((front, back))
        return front, back

    def material(self, slot, width, height, *, base=None, surface=None, transmission=None, normal=None,
                 factors=None):
        """Allocate stacked RGBA8 layers. Indices select layers, factors still multiply maps."""
        channels = (base, surface, transmission, normal)
        layers = {i for i in channels if i is not None}
        if (not layers or any(type(i) is not int for i in layers) or layers != set(range(len(layers)))
                or slot in self.materials or not any(o.slot == slot for o in self.outputs)):
            raise ValueError("Expected a bound slot and dense zero-based material layers")
        handle = self._array(width, height * len(layers))
        self._maps[handle] = channels
        self.materials[slot] = handle
        if factors is not None:
            self.surfaces[slot] = dict(factors)
        return handle

    def dispatch(self, source, entry, threads, groups, reads, write):
        """Bind (name, handle) reads in slot order followed by one writable image."""
        self._passes.append(dict(hlsl=source, entry=entry, threads=threads, groups=groups,
                                 reads=list(reads), write=write))

    def finish(self, mesh):
        if not self.outputs:
            raise ValueError("A GPU pose requires nonempty bind geometry")
        self._pose.build(self, mesh)
        description = dict(outputs=[len(o.points) for o in self.outputs], words=self.words,
                           arrays=self._arrays, passes=self._passes, feedback=self._feedback, maps=self._maps)
        (self._cache.root / f"{self.key}.pose").write_text(json.dumps(description), encoding="utf8")
        # Nothing from evaluated Blender data may survive this bind.
        self.outputs.clear()
        self._passes.clear()
        self._pose = self._cache = self.coordinates = None

    def frame(self, pose, streams):
        params = tuple(float(v) for v in pose.parameters)
        lo, hi = (tuple(float(v) for v in corner) for corner in pose.bounds)
        if not (0 < len(params) == self.words <= 16384 and len(params) % 4 == 0
                and len(lo) == len(hi) == 3 and all(x <= y for x, y in zip(lo, hi))
                and all(math.isfinite(x) for x in (*params, *lo, *hi))):
            raise ValueError("Expected aligned GPU pose parameters and finite ordered bounds")
        job = dict(program=self.key, streams=streams, parameters=params, bounds=(lo, hi))
        if self._feedback:
            if type(pose.step) is not int:
                raise ValueError("Persistent state needs an integer step")
            job["step"] = pose.step
            self.last_step = pose.step
        if pose.lod_scale is not None:
            job["lod_scale"] = float(pose.lod_scale)
        return job

    def remove(self, root):
        (root / f"{self.key}.pose").unlink(missing_ok=True)
        for _, _, token in self._arrays:
            if token is not None:
                (root / f"{token}.table").unlink(missing_ok=True)
