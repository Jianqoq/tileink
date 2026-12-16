"""Join two Sampling Lab runs by case, validating coverage before reporting.

Only standard-library dependencies. No backend-specific tolerances are
implied by the report. Use --max-delta to enforce a numeric quality limit.
"""
import argparse
import csv
from html import escape
from itertools import product
import json
import math
from pathlib import Path

SEQUENCES = ("Pcg", "OwenSobol", "Stbn", "ZPlusPlus")
CASES = [("fixed", n) for n in (1, 2, 4, 8, 16, 64, 256)] + [("adaptive", 4)]
SIGNALS = ("all", "checker", "line", "power", "triangle", "hdr")
ERROR = ("bias", "mae", "rmse", "variance", "max_error", "motion_rms", "static_rms")
TIMING = ("fps", "gpu_ms_p50", "gpu_ms_p95", "texture_bytes", "table_bytes")
REUSE = ("Initial", "DI", "GI", "PT", "EnhancedFixed", "Enhanced")
SPARSE = ("Local", "ReplayPT", "Full", "NoPairs", "NoFootprints", "NoForcedNEE",
          "NoAlternate", "NoRGB", "NoSuppression", "Compact")
RESIDUAL = ("bias", "rmse", "static_rms", "motion_rmse", "motion_rms")


def resampling(directory, filename="restir.csv", cases=REUSE):
    result = {}
    with (directory / filename).open(encoding="utf-8", newline="") as file:
        for row in csv.DictReader(file):
            case = row.pop("case")
            if case in result:
                raise ValueError(f"Duplicate ReSTIR result {case}")
            values = {k: float(x) for k, x in row.items() if x}
            if not set(TIMING[:-1] + RESIDUAL).issubset(values) or not all(
                math.isfinite(x) and (k == "bias" or x >= 0) for k, x in values.items()
            ):
                raise ValueError(f"Invalid ReSTIR result {case}")
            if values["fps"] <= 0 or not 0 < values["gpu_ms_p50"] <= values["gpu_ms_p95"]:
                raise ValueError(f"Invalid ReSTIR timing {case}")
            result[case] = values
    if set(result) != set(cases):
        raise ValueError(f"Incomplete ReSTIR matrix for {directory}")
    return result


def rows(path, quality):
    result = {}
    with path.open(encoding="utf-8", newline="") as file:
        for row in csv.DictReader(file):
            case = (row.pop("sequence"), row.pop("mode"), int(row.pop("spp")))
            if quality:
                case = (*case, row.pop("signal"))
            if case in result:
                raise ValueError(f"Duplicate measurement in {path} {case}")
            values = {k: float(x) for k, x in row.items() if x}
            required = ERROR if quality else TIMING
            if not set(required).issubset(values) or not all(map(math.isfinite, values.values())):
                raise ValueError(f"Missing or non-finite measurement in {path} {case}")
            if any(v < 0 for k, v in values.items() if k != "bias"):
                raise ValueError(f"Negative measurement in {path} {case}")
            if quality and case[-1] == "all":
                if not all(0 <= values[k] <= 1 for k in ("low_frequency", "peak_bin")):
                    raise ValueError(f"Invalid spectrum in {path} {case}")
            if not quality and (values["fps"] <= 0 or not 0 < values["gpu_ms_p50"] <= values["gpu_ms_p95"]):
                raise ValueError(f"Invalid performance in {path} {case}")
            result[case] = values
    return result


def load(directory):
    perf = rows(directory / "performance.csv", False)
    quality = rows(directory / "quality.csv", True)
    expected = {(s, mode, n) for s, (mode, n) in product(SEQUENCES, CASES)}
    if set(perf) != expected or set(quality) != {(*k, label) for k in expected for label in SIGNALS}:
        raise ValueError(f"Incomplete case matrix for {directory}")
    return [
        dict(seq=s, mode=mode, spp=n, perf=perf[s, mode, n],
             quality={k: quality[s, mode, n, k] for k in SIGNALS})
        for s, (mode, n) in product(SEQUENCES, CASES)
    ]


def all_reuse(directory):
    results = resampling(directory)
    sparse = resampling(directory, "ablation.csv", SPARSE)
    for key in RESIDUAL:
        if abs(sparse["Full"][key] - sparse["Compact"][key]) > 1e-7:
            raise ValueError(f"Compaction changed {key} in {directory}")
    return {**results, **sparse}


def snapshot(directory):
    cases = all_reuse(directory)
    for row in load(directory):
        label = f"{row['seq']}/{row['mode']}/{row['spp']}"
        cases[label] = {**row["perf"], **{
            f"{signal}.{name}": v for signal, quality in row["quality"].items()
            for name, v in quality.items()
        }}
    return cases


def compare(current, prior, slowdown, tolerance):
    """GPU timestamps are often just a few ticks. Allow 3 us of quantization noise."""
    if current.keys() != prior.keys():
        raise ValueError("Baseline case matrix differs")
    for case, values in current.items():
        old = prior[case]
        required = set(old).union(values).difference({"heap_base_bytes", "heap_observed_bytes"})
        for key in sorted(required):
            if key not in values or key not in old:
                raise ValueError(f"Missing baseline metric {case}.{key}")
            a, b = old[key], values[key]
            if key == "fps":
                bad = a > b * (1 + slowdown)
            elif key.startswith("gpu_ms_"):
                bad = b > a * (1 + slowdown) + 0.003
            elif key.endswith("_bytes"):
                bad = b > a
            else:
                bad = abs(b) > abs(a) + tolerance
            if bad:
                yield f"{case} {key} {a:.8g} -> {b:.8g}"


def threshold(text):
    x = float(text)
    if not math.isfinite(x) or x < 0:
        raise argparse.ArgumentTypeError("Expected a finite nonnegative tolerance")
    return x


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("dx12", type=Path)
    cli.add_argument("vulkan", type=Path)
    cli.add_argument("output", type=Path)
    cli.add_argument("--max-delta", type=threshold)
    cli.add_argument("--baseline", nargs=2, type=Path, metavar=("DX12", "VULKAN"))
    cli.add_argument("--max-slowdown", type=threshold, default=0.25)
    cli.add_argument("--quality-slack", type=threshold, default=1e-5)
    args = cli.parse_args()
    data = [load(args.dx12), load(args.vulkan)]
    reuse = [all_reuse(args.dx12), all_reuse(args.vulkan)]
    delta = max(abs(value - right["quality"][signal][key])
                for left, right in zip(*data, strict=True)
                for signal, metrics in left["quality"].items()
                for key, value in metrics.items())
    delta = max(delta, max(abs(reuse[0][s][k] - reuse[1][s][k])
                           for s in reuse[0] for k in RESIDUAL))
    print(f"{len(data[0]) + len(reuse[0])} configurations per backend, largest quality metric delta {delta:.9g}")
    failures = []
    if args.max_delta is not None and delta > args.max_delta:
        failures.append(f"Quality tolerance check failed: {delta:.9g} > {args.max_delta}")
    if args.baseline:
        for backend, folder, baseline in zip(("DX12", "Vulkan"), (args.dx12, args.vulkan),
                                             args.baseline, strict=True):
            if folder.resolve() == baseline.resolve():
                raise ValueError("Baseline must be independent of the new measurement")
            failures.extend(f"{backend} {msg}" for msg in compare(
                snapshot(folder), snapshot(baseline), args.max_slowdown, args.quality_slack))
    summary = f"每端 {len(data[0]) + len(reuse[0])} 组 · 双后端质量指标最大差 {delta:.9g}"
    if args.baseline:
        summary += f" · 回归阈值 {args.max_slowdown:.1%} · 质量容差 {args.quality_slack:g}"
    status = f"{len(failures)} 项超限" if failures else ("基线检查通过" if args.baseline else "未指定历史基线")
    panel = f"<p><strong>{status}</strong>　{summary}</p>"
    if failures:
        panel += '<details open><summary>超限项 · 历史 → 本轮</summary><pre>'
        panel += escape("\n".join(failures)) + "</pre></details>"
    template = Path(__file__).with_suffix(".html").read_text(encoding="utf-8")
    template = template.replace("<!--STATUS-->", panel)
    template = template.replace("/*REUSE*/", json.dumps(reuse).replace("<", r"\u003c"))
    args.output.write_text(template.replace("/*DATA*/", json.dumps(data).replace("<", r"\u003c")),
                           encoding="utf-8")
    if failures:
        raise SystemExit("Sampling regressions\n" + "\n".join(failures))
    if args.baseline:
        print("Both backend baselines passed")


if __name__ == "__main__":
    main()
