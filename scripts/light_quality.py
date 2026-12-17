"""Compare two single-threaded sampling_query --show-output logs.

The known sum of the two test weights is four. Compare moments instead
of requiring the same candidate at discontinuous probability thresholds.
"""

import argparse
import json
import math
import re
from pathlib import Path


CASES = {"bvh", "grid", "clip", "bvh-di", "grid-di", "clip-di"}
TOLERANCES = {
    "mean": 0.015,
    "variance": 0.025,
    "correlation": 0.04,
    "motion": 0.03,
    "bright_fraction": 0.01,
}


def read(path):
    raw = path.read_bytes()
    text = raw.decode("utf-16" if raw.startswith(b"\xff\xfe") else "utf-8-sig")
    rows = {}
    for line in text.splitlines():
        if not line.startswith("light-quality "):
            continue
        _, case, *values = line.split()
        if case in rows or len(values) != len(TOLERANCES):
            raise ValueError(f"{path} has a duplicate or malformed row for {case}")
        row = dict(zip(TOLERANCES, map(float, values)))
        if not all(map(math.isfinite, row.values())) or abs(row["mean"] - 4) > 0.06:
            raise ValueError(f"{path} failed the reference check for {case}")
        rows[case] = row
    if set(rows) != CASES or "test result: ok." not in text or "test result: FAILED" in text:
        raise ValueError(f"{path} needs a completed GPU run with all six cases")
    return rows, sampling_checks(path, text) | path_checks(path, text)


def path_checks(path, text):
    """Cross-check the GPU surface proposals and require the actual hardware cases."""
    measurements = {}
    n = 113 * 113
    for line in text.splitlines():
        if not line.startswith("layer "):
            continue
        row = re.fullmatch(r"layer ([0-5]) valid (\d+) reflected (\d+) energy (\S+) axis (\S+)", line)
        if not row:
            raise ValueError(f"{path} invalid layer output: {line}")
        layer, valid, reflected, energy, axis = map(float, row.groups())
        if (layer in measurements or not 0 <= reflected <= valid <= n or valid == 0
                or not 0 <= energy <= 1 or not -1 <= axis <= 1):
            raise ValueError(f"{path} inconsistent layer {layer}")
        measurements[int(layer)] = (valid / n, reflected / n, energy, axis)
    if len(measurements) != 6:
        raise ValueError(f"{path} requires all six GPU material layers")
    for name in ("boundary_sides_and_mapped_vertices", "compacts_nested_boundaries_and_tracks_probability"):
        if f"test light_secondary::light_secondary_{name} ... ok" not in text:
            raise ValueError(f"{path} missing GPU boundary case {name}")
    # At normal incidence the unit disk cuts the anisotropic GGX slope
    # distribution at probability 1/sqrt((1+alpha_x^2)*(1+alpha_y^2)).
    anisotropic = 1 / math.sqrt(2 * (1 + 0.16**2))
    for index, expected in ((0, 0.5), (2, anisotropic), (3, anisotropic)):
        if abs(measurements[index][0] - expected) > 0.015:
            raise ValueError(f"{path} incorrect GGX mass for material {index}")
    if abs(measurements[0][2] - (1 - math.log(2))) > 0.015:
        raise ValueError(f"{path} GGX single scattering albedo")
    if not measurements[2][3] > 0.12 or not measurements[3][3] < -0.12:
        raise ValueError(f"{path} anisotropy did not follow rotation")
    if abs(measurements[1][1] - measurements[4][1]) <= 30 / n:
        raise ValueError(f"{path} film did not affect Fresnel sampling")
    result = {"ggx.albedo": measurements[0][2]}
    for i, (valid, reflected, _, axis) in measurements.items():
        result[f"layer{i}.mass"] = valid
        result[f"layer{i}.reflection"] = reflected
        result[f"layer{i}.axis"] = axis
    return result


def sampling_checks(path, text):
    """Require measurements, so an unsupported device cannot silently pass."""
    metrics = {}

    def record(key, raw, expected, tolerance):
        value = float(raw)
        if key in metrics or not math.isfinite(value) or abs(value - expected) > tolerance:
            raise ValueError(f"{path} invalid {key} measurement {raw}")
        metrics[key] = value

    for mode, values in re.findall(r"^length (\w+)[^\n]*? means \[([^\]]+)\]", text, re.M):
        for bounce, value in enumerate(values.split(",")):
            record(f"{mode}.{bounce}", value, 1.0, 0.045)
    for kind, valid in re.findall(r"^scatter (\w+)[^\n]*?\s+valid=(\S+)", text, re.M):
        # Normal-incidence VNDF validity is 1 / (1 + roughness^4).
        expected = {"Lambert": 1., "Ggx": 16 / 17, "Layered": .3 + .45 * 16 / 17 + .25 / 2}
        record(kind, valid, expected[kind], 0.008)
    for ratio in re.findall(r"^Lambert MSE ratio (\S+)", text, re.M):
        record("Lambert.mse_ratio", ratio, 1 / 8, 0.025)
    required = {f"{mode}.{i}" for mode in ("Split", "Fixed", "Combined", "Adaptive")
                for i in range(3)}
    required.update(("Lambert", "Ggx", "Layered", "Lambert.mse_ratio"))
    if set(metrics) != required:
        raise ValueError(f"{path} incomplete sampling measurements: {required - set(metrics)}")
    return metrics


def compare(left, right):
    deltas = {}
    for field, tolerance in TOLERANCES.items():
        delta = max(abs(left[k][field] - right[k][field]) for k in CASES)
        if delta > tolerance:
            raise ValueError(f"{field} delta {delta} exceeds {tolerance}")
        deltas[field] = delta
    return deltas


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dx12", type=Path)
    parser.add_argument("vulkan", type=Path)
    args = parser.parse_args()
    (dx, dx_checks), (vk, vk_checks) = read(args.dx12), read(args.vulkan)
    delta = {k: abs(dx_checks[k] - vk_checks[k]) for k in dx_checks}
    for key, difference in delta.items():
        if difference > (0.025 if key.split(".")[-1].isdigit() else 0.01):
            raise ValueError(f"Sampling mismatch for {key}: {difference}")
    print(json.dumps(dict(dx12=dx, vulkan=vk, max_delta=compare(dx, vk),
                          sampling=dict(dx12=dx_checks, vulkan=vk_checks, delta=delta)), indent=2))
