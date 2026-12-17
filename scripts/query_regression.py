"""Run GPU query workloads serially. Preserve raw timings, including slow frames."""
import argparse
import json
import math
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
CASES = {
    "flight": "query_flight tlas",
    "local": "query_stress 100000 1 1024 1920 compact tlas",
    "world": "query_stress 100000 1 1024 1920 world tlas",
    "sparse": "query_stress 100000 1 1024 1920 queue tlas 16",
    "reuse": "query_reuse shared 960 8",
    "budget": "query_reuse quad 960 2",
}
BACKENDS = ("dx12", "vulkan")
WARMUP = 6


def flight_tail(frames):
    """Attribute the slowest 1% without excluding a rebuild or startup outlier."""
    timed = [(float(p) + float(q), int(i), update) for i, p, q, update, _ in frames[WARMUP:]]
    if not timed or any(not math.isfinite(t) or t <= 0 for t, _, _ in timed):
        raise ValueError("flight: invalid timed frame")
    worst = sorted(timed, reverse=True)[:math.ceil(len(timed) / 100)]
    result = {"tail_frames": [i for _, i, _ in worst],
              "tail_rebuilds": sum(u == "Rebuild" for _, _, u in worst)}
    for k in ("Rebuild", "Refit"):
        times = sorted(t for t, _, mode in timed if mode == k)
        if times:
            result[k.lower()] = dict(count=len(times), median=times[(len(times)-1)//2],
                                     p99=times[math.ceil(.99*len(times))-1], maximum=times[-1])
    return result


def flight_startup(log, expected, mode=None):
    frames = re.findall(r"frame=(\d+) pose=([\d.]+) query=([\d.]+) update=(\w+) layout=(\w+)", log)
    if len(frames) != expected + WARMUP or any(int(f[0]) != i for i, f in enumerate(frames)):
        raise ValueError("flight: incomplete startup or frame trace")
    # Flight never requests a layout change. A rebuild may change capacity,
    # but even a single transient switch invalidates the comparison.
    expected_layout = {"tlas": "Standard", "ptlas": "Partitioned"}[mode or CASES["flight"].split()[1]]
    if frames[0][4] != expected_layout:
        raise ValueError(f"flight: expected {expected_layout}, got {frames[0][4]}")
    for index, _, _, _, mode in frames:
        if mode != frames[0][4]:
            raise ValueError(f"flight: layout changed at frame {index}")
    # Keep initial construction out of steady-state percentiles, not the hard limit.
    samples = [(float(p) + float(q), int(i), u, layout) for i, p, q, u, layout in frames[:24]]
    worst, frame, update, layout = max(samples)
    warm, index, method, mode = max(samples[:WARMUP])
    elapsed = [int(t) for t in re.findall(r"elapsed_us=(\d+)", log)]
    if elapsed and (len(elapsed) != len(frames) or any(b < a for a, b in zip(elapsed, elapsed[1:]))):
        raise ValueError("flight: inconsistent startup clock")
    return dict(**flight_tail(frames), first_gap_ms=(elapsed[1] - elapsed[0]) / 1000 if elapsed else None,
                first_frame_ms=elapsed[0] / 1000 if elapsed else None, startup_ms=worst, startup_frame=frame, startup_update=update, startup_layout=layout,
                startup_rebuilds=sum(u == "Rebuild" for _, _, u, _ in samples),
                warmup_ms=warm, warmup_frame=index, warmup_update=method, warmup_layout=mode)


def parse(name, log, expected, *, flight_mode=None):
    fields = dict(re.findall(r"(\w+)=(\S+)", log))
    trace = json.loads(next((line[10:] for line in log.splitlines() if line.startswith("gpu_trace=")), "[]"))
    if len(trace) != expected or int(fields["samples"]) != expected:
        raise ValueError(f"{name}: incomplete trace")
    if not all(math.isfinite(t) and t > 0 for t in trace):
        raise ValueError(f"{name}: invalid GPU samples")
    # P99 can hide an isolated stall. Save its one-based sample number
    # before sorting, without counting the workload's warmup.
    slowest = trace.index(max(trace)) + 1
    trace.sort()
    keys = ["fps", "gpu", "p95", "p99", "max_ms", "mem", "start_mib", "end_mib", "error"]
    keys += ["velocity"] if name in ("flight", "local", "world") else []
    keys += ["position"] if name in ("world", "local") else []
    result = {key: float(fields[key]) for key in keys}
    if not all(math.isfinite(x) and x >= 0 for x in result.values()):
        raise ValueError(f"{name}: invalid metrics")
    if min(result["fps"], result["mem"]) <= 0:
        raise ValueError(f"{name}: missing timing or heap measurement")
    for key, rank in (("gpu", 50), ("p95", 95), ("p99", 99), ("max_ms", 100)):
        if abs(result[key] - trace[math.ceil(expected * rank / 100) - 1]) > 0.000006:
            raise ValueError(f"{name}: inconsistent {key}")
    for key in ("trees", "actor") if name == "flight" else ("hits",):
        result[key] = int(fields[key])
        if result[key] <= 0:
            raise ValueError(f"{name}: empty result")
    result["slowest_sample"] = slowest
    if name == "flight":
        result.update(flight_startup(log, expected, flight_mode))
    result["hash"] = fields["hash"]
    if name in ("local", "world"):
        result["material_hash"] = fields["material_hash"]
    return result


def check(rows, baseline, slowdown, growth, max_frame_ms=None, max_first_gap_ms=None):
    failures = []
    for api in BACKENDS:
        for name in CASES:
            key = f"{api}/{name}"
            if key not in rows:
                failures.append(f"{key}: missing result")
                continue
            row = rows[key]
            if name == "flight" and max_first_gap_ms is not None:
                gap = row.get("first_gap_ms")
                if gap is None or gap > max_first_gap_ms:
                    failures.append(f"{key}: first completion gap {gap} ms, expected <= {max_first_gap_ms}")
            if max_frame_ms is not None and row.get("warmup_ms", 0) > max_frame_ms:
                failures.append(f"{key}: warmup frame {row['warmup_frame']} "
                                f"({row['warmup_update']} {row['warmup_layout']}) took {row['warmup_ms']:.3f} ms")
            if max_frame_ms is not None and row["max_ms"] > max_frame_ms:
                failures.append(f"{key}: timed sample {row['slowest_sample']} took {row['max_ms']:.3f} ms")
            if row["error"] > 1e-5 or row.get("velocity", 0) > (0.002 if name == "flight" else 0.001) or row.get("position", 0) > 1e-5:
                failures.append(f"{key}: numerical error")
            if row["end_mib"] - row["start_mib"] > growth:
                failures.append(f"{key}: heap grew during playback")
            if baseline is None:
                continue
            before = baseline[key]
            for field in ("gpu", "p95", "p99"):
                if row[field] > before[field] * (1 + slowdown):
                    failures.append(f"{key}: {field} regression")
            if row["fps"] * (1 + slowdown) < before["fps"]:
                failures.append(f"{key}: FPS regression")
            if row["mem"] > before["mem"] + growth:
                failures.append(f"{key}: peak memory regression")
            # Timestamp feedback changes draw counts. Its estimator is checked
            # against the analytic solution, not a particular allocation hash.
            if name != "budget" and row["hash"] != before["hash"]:
                failures.append(f"{key}: changed output")
            for field in ("trees", "actor", "hits", "material_hash"):
                if row.get(field) != before.get(field):
                    failures.append(f"{key}: changed {field}")
        if f"{api}/local" not in rows or f"{api}/world" not in rows:
            continue
        for field in ("hits", "material_hash"):
            if rows[f"{api}/local"][field] != rows[f"{api}/world"][field]:
                failures.append(f"{api}: world mismatch in {field}")
    # Geometry and categorical metadata are exact. FP32 motion vectors can
    # differ between DXIL and SPIR-V, so compare their errors above.
    for name in CASES:
        if not all(f"{api}/{name}" in rows for api in BACKENDS):
            continue
        for key in ("hits", "trees", "actor", "material_hash"):
            if rows[f"dx12/{name}"].get(key) != rows[f"vulkan/{name}"].get(key):
                failures.append(f"{name}: backend mismatch in {key}")
    return failures


def measurement_environment(cycles):
    # Never inherit tracing destinations, injected startup jobs or validation.
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("TILEINK_QUERY_") and key != "TILEINK_TEST_VALIDATION"}
    env.update(TILEINK_QUERY_CYCLES=str(cycles), TILEINK_QUERY_TRACE="1")
    return env


def collect(folder, cycles):
    env = measurement_environment(cycles)
    rows, errors = {}, []
    for api in BACKENDS:
        flags = [] if api == "dx12" else ["--no-default-features", "--features", "vulkan"]
        build = ["cargo", "build", "--release", "--message-format=json-render-diagnostics", *flags]
        for example in sorted({command.split()[0] for command in CASES.values()}):
            build += ["--example", example]
        messages = subprocess.check_output(build, cwd=ROOT, env=env, text=True)
        artifacts = {item["target"]["name"]: item["executable"]
                     for item in map(json.loads, messages.splitlines()) if item.get("executable")}
        for name, command in CASES.items():
            example, *args = command.split()
            path = folder / f"{api}-{name}.log"
            with path.open("w", encoding="utf-8") as log:
                proc = subprocess.run([artifacts[example], *args], cwd=ROOT, env=env,
                                      stdout=log, stderr=subprocess.STDOUT, check=False)
            # A numerical guard may fail after printing complete metrics.
            # Keep the evidence and still exercise the second backend.
            if proc.returncode:
                errors.append(f"{api}/{name}: exit {proc.returncode}, see {path.name}")
            try:
                row = parse(name, path.read_text(encoding="utf-8"), 12 * cycles - 5)
            except (ValueError, TypeError, KeyError) as exc:
                errors.append(f"{api}/{name}: invalid report ({exc}), see {path.name}")
                continue
            rows[f"{api}/{name}"] = row
            print(api, name, row, flush=True)
    return rows, errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="new directory for logs and summary.json")
    parser.add_argument("--baseline", type=Path, help="previous summary.json")
    parser.add_argument("--cycles", type=int, default=84, help="12 frames/cycle, 6 warmup frames")
    parser.add_argument("--slowdown", type=float, default=0.15)
    parser.add_argument("--growth-mib", type=float, default=8.0)
    parser.add_argument("--max-frame-ms", type=float, help="GPU limit for timed samples and flight warmup")
    parser.add_argument("--max-first-gap-ms", type=float,
                        help="wall time limit between flight frames 0 and 1, including CPU preparation")
    args = parser.parse_args()
    if args.max_first_gap_ms is not None and (not math.isfinite(args.max_first_gap_ms) or args.max_first_gap_ms <= 0):
        parser.error("--max-first-gap-ms must be finite and positive")
    if args.max_frame_ms is not None and (not math.isfinite(args.max_frame_ms) or args.max_frame_ms <= 0):
        parser.error("--max-frame-ms must be finite and positive")
    if not 9 <= args.cycles <= 10000 or not all(
            math.isfinite(n) and n >= 0 for n in (args.slowdown, args.growth_mib)):
        parser.error("expected 9..10000 cycles and finite, nonnegative regression limits")
    baseline = None
    if args.baseline:
        prior = json.loads(args.baseline.read_text(encoding="utf-8"))
        if prior["cycles"] != args.cycles or prior["cases"] != CASES:
            parser.error("baseline uses different cases or playback length")
        baseline = prior["rows"]
        if not all(f"{api}/{name}" in baseline for api in BACKENDS for name in CASES):
            parser.error("baseline is incomplete")
    args.folder.mkdir(parents=True, exist_ok=False)
    rows, failures = collect(args.folder, args.cycles)
    failures += check(rows, baseline, args.slowdown, args.growth_mib, args.max_frame_ms, args.max_first_gap_ms)
    report = dict(cycles=args.cycles, cases=CASES, rows=rows, failures=failures,
                  slowdown=args.slowdown, growth_mib=args.growth_mib, max_frame_ms=args.max_frame_ms,
                  max_first_gap_ms=args.max_first_gap_ms)
    (args.folder / "summary.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
