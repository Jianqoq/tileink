"""Collect cold query_flight runs. One device and one fresh process at a time."""
import argparse
from datetime import datetime
import hashlib
import json
import math
import os
import re
from pathlib import Path
import subprocess
import time

import query_regression as regression

# 18 cycles use 217 frames in the forest workload (including six startup frames).
CYCLES = 18
FRAMES = 217
FIELDS = "timestamp,clocks.gr,clocks.mem,pstate,utilization.gpu,utilization.memory,memory.used,power.draw"


def shader_digest(path, api):
    # The native cache stores a fixed header before the compiled payload.
    payload = path.read_bytes()
    magic = {"dx12": b"DXBC", "vulkan": bytes.fromhex("03022307")}
    if not payload.startswith(b"TILEINKSHADER-01") or payload[88:92] != magic[api]:
        raise ValueError(f"{path}: invalid shader or wrong backend for {api}")
    return hashlib.sha256(payload).hexdigest()


def check_telemetry(path, start, end):
    # A monitor can exit during launch or leave a truncated final line.
    times = []
    for line in path.read_text(encoding="utf-8").splitlines():
        try:
            stamp, core, memory, state, *rest = map(str.strip, line.split(","))
            if (len(rest) == 4 and core.isdigit() and memory.isdigit()
                    and re.fullmatch("P[0-9]+", state)):
                times.append(datetime.strptime(stamp, "%Y/%m/%d %H:%M:%S.%f").timestamp() * 1000)
        except ValueError:
            continue
    # A sample after process exit cannot fill a gap before exit.
    if not any(max(start, end - 500) <= t <= end for t in times):
        raise ValueError(f"{path}: incomplete GPU telemetry")


def measure(exe, folder, idle):
    folder.mkdir(parents=True)
    env = dict(os.environ, TILEINK_QUERY_TRACE="1", TILEINK_QUERY_CYCLES=str(CYCLES),
               TILEINK_NATIVE_SHADER_CACHE_DIR=str(folder / "shaders"),
               TILEINK_NATIVE_PIPELINE_CACHE_DIR=str(folder / "pipelines"))
    for name in ("TILEINK_TEST_VALIDATION", "TILEINK_QUERY_CAPTURE",
                 "TILEINK_QUERY_PIPELINE_RECORD", "TILEINK_QUERY_PIPELINE_MANIFEST"):
        env.pop(name, None)
    with (folder / "device.csv").open("wb") as stats, (folder / "trace.log").open("wb") as log:
        monitor = subprocess.Popen(["nvidia-smi", "--query-gpu=" + FIELDS,
                                    "--format=csv,noheader,nounits", "-lms", "20"],
                                   stdout=stats, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            time.sleep(idle)
            if monitor.poll() is not None:
                raise RuntimeError("nvidia-smi did not stay active")
            start = time.perf_counter()
            launch_ms = time.time_ns() // 1000000
            subprocess.run([str(exe), "tlas"], stdout=log, stderr=subprocess.STDOUT,
                           env=env, timeout=120, check=True)
            wall = (time.perf_counter() - start) * 1000
        finally:
            monitor.terminate()
            monitor.wait(timeout=10)
    meta = dict(launch_ms=launch_ms, wall_ms=wall, idle_s=idle,
                shader_files=len(list((folder / "shaders").rglob("*.shader"))),
                pipeline_files=len(list((folder / "pipelines").rglob("*.shader"))))
    (folder / "run.json").write_text(json.dumps(meta), encoding="utf-8")


def distribution(values, threshold):
    data = sorted(values)
    if not data or not all(math.isfinite(t) and t > 0 for t in data):
        raise ValueError("empty or invalid timing samples")
    n = len(data)
    slow = sum(t > threshold for t in data)
    result = {key: data[math.ceil(n * rank / 100) - 1]
              for key, rank in (("median", 50), ("p95", 95), ("p99", 99), ("max", 100))}
    return dict(result, n=n, slow=slow, slow_pct=100 * slow / n)


def summarize(trials, threshold):
    # The worst frame per launch exposes clustered stalls hidden in pooled P99.
    return {
        "first_frame": distribution((t[0] for t in trials), threshold),
        "worst_per_start": distribution(map(max, trials), threshold),
        "startup_window": distribution((x for t in trials for x in t[:24]), threshold),
        "all_frames": distribution((x for t in trials for x in t), threshold),
        "steady": distribution((x for t in trials for x in t[regression.WARMUP:]), threshold),
    }


def read_run(folder, idle):
    info = json.loads((folder / "run.json").read_text(encoding="utf-8"))
    if info["idle_s"] != idle:
        raise ValueError(f"{folder}: idle interval changed")
    shaders = sorted((folder / "shaders").rglob("*.shader"))
    pipelines = list((folder / "pipelines").rglob("*.shader"))
    if (not shaders or not pipelines or info["shader_files"] != len(shaders)
            or info["pipeline_files"] != len(pipelines)):
        raise ValueError(f"{folder}: missing cache artifacts")
    log = (folder / "trace.log").read_text(encoding="utf-8")
    row = regression.parse("flight", log, FRAMES - regression.WARMUP)
    if not row["first_frame_ms"]:
        raise ValueError(f"{folder}: no startup clock")
    # Sum in integer nanoseconds as both terms are printed to six decimals in ms.
    times = [(round(float(p) * 1e6) + round(float(q) * 1e6)) / 1e6
             for p, q in re.findall(r"frame=\d+ pose=([\d.]+) query=([\d.]+)", log)]
    steady = json.loads(next(s[10:] for s in log.splitlines() if s.startswith("gpu_trace=")))
    if len(times) != FRAMES or any(abs(t - x) > 0.000002
                                   for t, x in zip(times[regression.WARMUP:], steady)):
        raise ValueError(f"{folder}: trace disagrees with frame timings")
    check_telemetry(folder / "device.csv", info["launch_ms"], info["launch_ms"] + info["wall_ms"])
    row["shaders"] = [shader_digest(f, folder.parent.name) for f in shaders]
    row["wall_ms"] = info["wall_ms"]
    row["pipeline_count"] = len(pipelines)
    return row, times


def report(base, threshold):
    manifest = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
    result = {"manifest": manifest, "threshold_ms": threshold}
    signatures = set()
    for api in regression.BACKENDS:
        rows, trials = zip(*(read_run(base / api / f"{i:03}", manifest["idle"])
                             for i in range(1, manifest["count"] + 1)))
        for row in rows:
            signatures.add(tuple(row[k] for k in ("hash", "trees", "actor", "error", "velocity")))
            if any(row[k] != rows[0][k] for k in ("shaders", "pipeline_count")):
                raise ValueError(f"{api}: shader artifacts changed between runs")
        section = summarize(trials, threshold)
        section["shaders"] = rows[0]["shaders"]
        section["pipeline_count"] = rows[0]["pipeline_count"]
        for k in ("first_frame_ms", "first_gap_ms", "wall_ms", "fps", "mem"):
            values = sorted(row[k] for row in rows)
            section[k] = {"median": values[(len(values) - 1) // 2], "max": values[-1]}
        result[api] = section
    if len(signatures) != 1:
        raise ValueError("calculation results changed across repetitions or APIs")
    result["output"] = signatures.pop()
    return result


def compare(before, after):
    if before["manifest"].get("gpu") != after["manifest"].get("gpu"):
        raise ValueError("GPU identity or driver changed or unavailable in one capture")
    for key in ("idle", "count", "fields"):
        if before["manifest"][key] != after["manifest"][key]:
            raise ValueError(f"{key} changed between workloads")
    if before["output"] != after["output"]:
        raise ValueError("calculation results changed")
    for api in regression.BACKENDS:
        for k in ("shaders", "pipeline_count"):
            if before[api][k] != after[api][k]:
                raise ValueError(f"{api}: {k} changed between workloads")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--runs", type=int, default=100)
    parser.add_argument("--idle", type=float, default=6)
    parser.add_argument("--threshold", type=float, default=10.0, help="strict GPU limit in ms")
    parser.add_argument("--baseline", type=Path, help="earlier capture directory")
    parser.add_argument("--report-only", action="store_true", help="read completed captures without launching")
    args = parser.parse_args()
    if args.runs < 1 or not 0 < args.idle <= 3600:
        parser.error("invalid sample count or idle interval")
    base = args.folder.resolve()
    if not math.isfinite(args.threshold) or args.threshold <= 0:
        parser.error("invalid GPU threshold")
    if not args.report_only:
        capture(base, args)
    current = report(base, args.threshold)
    output = {"current": current}
    if args.baseline:
        output["baseline"] = report(args.baseline, args.threshold)
        compare(output["baseline"], current)
    (base / "summary.json").write_text(json.dumps(output, indent=2), encoding="utf-8")
    for api in regression.BACKENDS:
        for k in ("first_frame", "worst_per_start", "all_frames"):
            print(api, k, current[api][k])


def capture(base, args):
    exes = {api: base / api / "query_flight.exe" for api in regression.BACKENDS}
    hashes = {api: hashlib.sha256(exe.read_bytes()).hexdigest() for api, exe in exes.items()}
    devices = subprocess.check_output(["nvidia-smi", "--query-gpu=uuid,driver_version",
                                       "--format=csv,noheader"], text=True).strip().splitlines()
    if len(devices) != 1:
        raise ValueError("cold-start telemetry requires one visible GPU")
    manifest = dict(hashes=hashes, idle=args.idle, count=args.runs, fields=FIELDS, gpu=devices[0])
    path = base / "manifest.json"
    if path.exists() and json.loads(path.read_text(encoding="utf-8")) != manifest:
        raise ValueError("changed workload, use a fresh folder")
    path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    for trial in range(1, args.runs + 1):
        for api in regression.BACKENDS:
            folder = base / api / f"{trial:03}"
            if (folder / "run.json").exists():
                continue
            if folder.exists():
                raise ValueError(f"incomplete trial at {folder}, preserve it and start a fresh series")
            measure(exes[api], folder, args.idle)
            print(trial, api, time.strftime("%H:%M:%S"), flush=True)


if __name__ == "__main__":
    main()
